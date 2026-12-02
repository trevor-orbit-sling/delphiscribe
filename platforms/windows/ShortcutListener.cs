using System.ComponentModel;
using System.Runtime.InteropServices;

namespace DelphiScribe;

internal sealed class ShortcutListener : NativeWindow, IDisposable
{
    private const int KeyPressed = 0x8001;
    private const int KeyReleased = 0x8002;
    private const int CancelRequested = 0x8003;

    private readonly Native.KeyboardCallback _callback;
    private readonly Native.WindowEventCallback _foregroundChanged;
    private readonly nint _hook;
    private readonly nint _focusHook;
    private bool _holding, _escapeHeld;
    private bool _disposed;

    internal Func<bool>? Enabled { get; init; }
    internal Func<bool>? IsRecording { get; init; }
    internal Action<FocusTarget>? Start { get; init; }
    internal Action? Finish { get; init; }
    internal Action? Cancel { get; init; }
    internal Action<nint>? FocusChanged { get; init; }

    internal ShortcutListener()
    {
        CreateHandle(new CreateParams { Parent = new nint(-3) });
        _callback = Filter;
        _foregroundChanged = (_, _, hwnd, _, _, _, _) => FocusChanged?.Invoke(hwnd);
        _hook = Native.SetWindowsHookEx(Native.KeyboardHook, _callback, Native.GetModuleHandle(null), 0);
        if (_hook == 0)
        {
            DestroyHandle();
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Windows rejected the dictation shortcut.");
        }

        _focusHook = Native.SetWinEventHook(
            Native.ForegroundEvent, Native.ForegroundEvent, 0, _foregroundChanged, 0, 0, Native.OutOfContext);
        if (_focusHook == 0)
        {
            Native.UnhookWindowsHookEx(_hook);
            DestroyHandle();
            throw new InvalidOperationException("Windows rejected foreground-window tracking.");
        }
    }

    private nint Filter(int code, nint message, nint data)
    {
        if (code == 0)
        {
            var key = Marshal.PtrToStructure<Native.KeyboardEvent>(data);
            if ((key.Flags & Native.KeyInjected) == 0)
            {
                bool down = (int)message is 0x100 or 0x104;
                bool up = (int)message is 0x101 or 0x105;
                if (key.Key == Native.F8)
                {
                    if (_holding && up)
                    {
                        _holding = false;
                        Native.PostMessage(Handle, KeyReleased, 0, 0);
                        return 1;
                    }
                    if (_holding && down)
                        return 1;
                    if (down && Enabled?.Invoke() == true && !TextInsertion.ModifierDown())
                    {
                        nint destination = Native.GetForegroundWindow();
                        if (destination != 0 && Native.PostMessage(Handle, KeyPressed, destination, 0))
                        {
                            _holding = true;
                            return 1;
                        }
                    }
                }
                if (key.Key == Native.Escape)
                {
                    if (_escapeHeld && up)
                    {
                        _escapeHeld = false;
                        return 1;
                    }
                    if (down && (_escapeHeld || IsRecording?.Invoke() == true))
                    {
                        if (!_escapeHeld)
                        {
                            _escapeHeld = true;
                            Native.PostMessage(Handle, CancelRequested, 0, 0);
                        }
                        return 1;
                    }
                }
            }
        }
        return Native.CallNextHookEx(_hook, code, message, data);
    }

    protected override void WndProc(ref Message message)
    {
        switch (message.Msg)
        {
            case KeyPressed:
                if (message.WParam == Native.GetForegroundWindow() &&
                    FocusTarget.Read(message.WParam) is { } target)
                    Start?.Invoke(target);
                return;
            case KeyReleased:
                Finish?.Invoke();
                return;
            case CancelRequested:
                Cancel?.Invoke();
                return;
            default:
                base.WndProc(ref message);
                return;
        }
    }

    public void Dispose()
    {
        if (_disposed)
            return;
        _disposed = true;
        Native.UnhookWinEvent(_focusHook);
        Native.UnhookWindowsHookEx(_hook);
        DestroyHandle();
    }
}
