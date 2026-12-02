using System.Runtime.InteropServices;
using System.Text;

namespace DelphiScribe;

internal sealed class WaveCapture : NativeWindow, IDisposable
{
    private const uint Mapper = uint.MaxValue;
    private const uint CallbackWindow = 0x10000;
    private const int DataMessage = 0x3C0;
    private const int BufferBytes = 1280; // 40 ms of mono 16 kHz signed PCM.
    private const int BufferCount = 4;
    private static readonly uint HeaderSize = (uint)Marshal.SizeOf<WaveHeader>();

    private readonly Dictionary<nint, Buffer> _buffers = new();
    private readonly System.Windows.Forms.Timer _watchdog = new() { Interval = 750 };
    private nint _input;
    private int _queued;
    private bool _stopping;
    private bool _deliver;
    private bool _disposed;
    private long _lastAudio;

    internal event Action<ArraySegment<byte>>? Audio;
    internal event Action? Finished;
    internal event Action<string>? Faulted;

    internal WaveCapture()
    {
        CreateHandle(new CreateParams { Parent = new nint(-3) });
        _watchdog.Tick += (_, _) =>
        {
            if (Environment.TickCount64 - _lastAudio < 3000)
                return;
            Faulted?.Invoke("Microphone audio stopped. Check the Windows input device.");
            Stop(true);
        };
    }

    internal void Start()
    {
        if (_input != 0)
            throw new InvalidOperationException("The microphone is still closing.");

        _stopping = false;
        _deliver = true;
        var format = new WaveFormat
        {
            Format = 1,
            Channels = 1,
            SamplesPerSecond = 16_000,
            BytesPerSecond = 32_000,
            BlockAlign = 2,
            BitsPerSample = 16
        };
        Check(waveInOpen(out _input, Mapper, ref format, Handle, 0, CallbackWindow), "Open the microphone");
        try
        {
            for (int index = 0; index < BufferCount; index++)
            {
                var buffer = new Buffer();
                _buffers.Add(buffer.Header, buffer);
                Check(waveInPrepareHeader(_input, buffer.Header, HeaderSize), "Prepare microphone capture");
                buffer.Prepared = true;
                Queue(buffer);
            }
            Check(waveInStart(_input), "Start recording");
            _lastAudio = Environment.TickCount64;
            _watchdog.Start();
        }
        catch
        {
            Stop(false);
            throw;
        }
    }

    internal void Stop(bool deliver)
    {
        if (_input == 0)
        {
            Finished?.Invoke();
            return;
        }

        _deliver &= deliver;
        if (_stopping)
            return;
        _stopping = true;
        _watchdog.Stop();

        uint reset = waveInReset(_input);
        if (reset != 0)
        {
            Faulted?.Invoke(Describe(reset, "Stop the microphone"));
            // A disconnected driver can return completed buffers before sending its window message.
            foreach (Buffer buffer in _buffers.Values)
            {
                const int done = 1;
                var header = Marshal.PtrToStructure<WaveHeader>(buffer.Header);
                if (buffer.Queued && (header.Flags & done) != 0)
                    Receive(buffer, header);
            }
        }

        if (_queued == 0)
            Close();
    }

    private void Queue(Buffer buffer)
    {
        Check(waveInAddBuffer(_input, buffer.Header, HeaderSize), "Queue microphone audio");
        buffer.Queued = true;
        _queued++;
    }

    protected override void WndProc(ref Message message)
    {
        if (message.Msg != DataMessage)
        {
            base.WndProc(ref message);
            return;
        }
        if (message.WParam != _input || !_buffers.TryGetValue(message.LParam, out Buffer? buffer) || !buffer.Queued)
            return;

        _lastAudio = Environment.TickCount64;
        Receive(buffer, Marshal.PtrToStructure<WaveHeader>(buffer.Header));
        if (_stopping)
        {
            if (_queued == 0)
                Close();
            return;
        }

        try
        {
            Queue(buffer);
        }
        catch (InvalidOperationException error)
        {
            Faulted?.Invoke(error.Message);
            Stop(true);
        }
    }

    private void Receive(Buffer buffer, WaveHeader header)
    {
        buffer.Queued = false;
        _queued--;
        int bytes = (int)Math.Min(header.Recorded, BufferBytes) & ~1;
        if (_deliver && bytes > 0)
            Audio?.Invoke(new ArraySegment<byte>(buffer.Data, 0, bytes));
    }

    private void Close()
    {
        if (_input == 0)
            return;
        foreach (Buffer buffer in _buffers.Values)
        {
            if (!buffer.Prepared || waveInUnprepareHeader(_input, buffer.Header, HeaderSize) == 0)
                buffer.Dispose();
        }
        _buffers.Clear();

        nint device = _input;
        _input = 0;
        uint closed = waveInClose(device);
        if (closed != 0)
            Faulted?.Invoke(Describe(closed, "Close the microphone"));
        Finished?.Invoke();
    }

    public void Dispose()
    {
        if (_disposed)
            return;
        _disposed = true;
        _watchdog.Dispose();

        // Reset returns every queued buffer before it succeeds. No window callbacks are needed
        // once the application is quitting, and driver-owned memory must stay pinned on error.
        if (_input != 0 && waveInReset(_input) == 0)
            Close();
        DestroyHandle();
    }

    private static void Check(uint code, string action)
    {
        if (code != 0)
            throw new InvalidOperationException(Describe(code, action));
    }

    private static string Describe(uint code, string action)
    {
        var message = new StringBuilder(256);
        return waveInGetErrorText(code, message, message.Capacity) == 0
            ? $"{action}. {message}"
            : $"{action}. Windows audio error {code}.";
    }

    private sealed class Buffer : IDisposable
    {
        private GCHandle _dataHandle;
        internal byte[] Data { get; } = new byte[BufferBytes];
        internal nint Header { get; }
        internal bool Prepared { get; set; }
        internal bool Queued { get; set; }

        internal Buffer()
        {
            _dataHandle = GCHandle.Alloc(Data, GCHandleType.Pinned);
            Header = Marshal.AllocHGlobal((int)HeaderSize);
            Marshal.StructureToPtr(new WaveHeader
            {
                Data = _dataHandle.AddrOfPinnedObject(),
                Length = BufferBytes
            }, Header, false);
        }

        public void Dispose()
        {
            Marshal.FreeHGlobal(Header);
            _dataHandle.Free();
        }
    }

    [StructLayout(LayoutKind.Sequential, Pack = 2)]
    private struct WaveFormat
    {
        internal ushort Format, Channels;
        internal uint SamplesPerSecond, BytesPerSecond;
        internal ushort BlockAlign, BitsPerSample, ExtraSize;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WaveHeader
    {
        internal nint Data;
        internal uint Length, Recorded;
        internal nuint User;
        internal uint Flags, Loops;
        internal nint Next;
        internal nuint Reserved;
    }

    [DllImport("winmm.dll")] private static extern uint waveInOpen(out nint input, uint device, ref WaveFormat format, nint callback, nint instance, uint flags);
    [DllImport("winmm.dll")] private static extern uint waveInPrepareHeader(nint input, nint header, uint size);
    [DllImport("winmm.dll")] private static extern uint waveInAddBuffer(nint input, nint header, uint size);
    [DllImport("winmm.dll")] private static extern uint waveInStart(nint input);
    [DllImport("winmm.dll")] private static extern uint waveInReset(nint input);
    [DllImport("winmm.dll")] private static extern uint waveInUnprepareHeader(nint input, nint header, uint size);
    [DllImport("winmm.dll")] private static extern uint waveInClose(nint input);
    [DllImport("winmm.dll", CharSet = CharSet.Unicode)] private static extern uint waveInGetErrorText(uint error, StringBuilder message, int length);
}
