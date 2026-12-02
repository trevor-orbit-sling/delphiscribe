using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading.Channels;

namespace DelphiScribe;

internal sealed record EngineEvent(
    [property: JsonPropertyName("event")] string Kind,
    [property: JsonPropertyName("id")] uint? Id,
    [property: JsonPropertyName("delta")] string? Delta,
    [property: JsonPropertyName("full")] string? Full,
    [property: JsonPropertyName("text")] string? Text,
    [property: JsonPropertyName("message")] string? Message,
    [property: JsonPropertyName("needs_recovery")] bool NeedsRecovery);

internal sealed class EngineClient : IDisposable
{
    private readonly Process _process;
    private readonly Channel<string> _commands = Channel.CreateBounded<string>(1024);
    private readonly CancellationTokenSource _stop = new();
    private readonly Action<EngineEvent> _receive;
    private int _closed;

    internal EngineClient(string model, Action<EngineEvent> receive)
    {
        _receive = receive;
        string folder = AppContext.BaseDirectory;
        var start = new ProcessStartInfo(Path.Combine(folder, "delphiscribe-engine.exe"))
        {
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
            WorkingDirectory = folder
        };
        start.ArgumentList.Add("--model");
        start.ArgumentList.Add(model);
        start.ArgumentList.Add("--runtime");
        start.ArgumentList.Add(Path.Combine(folder, "runtime"));

        _process = Process.Start(start)
            ?? throw new InvalidOperationException("The local transcription engine did not start.");
        _ = ReadEvents(_stop.Token);
        _ = WriteCommands(_stop.Token);
        _ = ReadDiagnostics(_stop.Token);
    }

    internal bool Send(string operation, uint id) =>
        _commands.Writer.TryWrite(JsonSerializer.Serialize(new { op = operation, id }));

    internal bool SendAudio(uint id, ArraySegment<byte> buffer) =>
        _commands.Writer.TryWrite(JsonSerializer.Serialize(new { op = "audio", id, pcm = Convert.ToBase64String(buffer) }));

    private async Task ReadEvents(CancellationToken stop)
    {
        try
        {
            while (await _process.StandardOutput.ReadLineAsync(stop) is { } line)
            {
                if (JsonSerializer.Deserialize<EngineEvent>(line) is { } @event)
                    _receive(@event);
            }
            End("The local transcription engine stopped.");
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested)
        {
        }
        catch (Exception error) when (error is IOException or JsonException or ObjectDisposedException)
        {
            End("The local transcription engine connection closed.");
        }
    }

    private async Task WriteCommands(CancellationToken stop)
    {
        try
        {
            await foreach (string line in _commands.Reader.ReadAllAsync(stop))
            {
                await _process.StandardInput.WriteLineAsync(line.AsMemory(), stop);
                await _process.StandardInput.FlushAsync(stop);
            }
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested)
        {
        }
        catch (Exception error) when (error is IOException or ObjectDisposedException)
        {
            End("Couldn’t send audio to the local transcription engine.");
        }
    }

    private async Task ReadDiagnostics(CancellationToken stop)
    {
        try
        {
            while (await _process.StandardError.ReadLineAsync(stop) != null)
            {
                // Drain diagnostics so the process cannot block on stderr.
            }
        }
        catch (Exception error) when (error is IOException or ObjectDisposedException or OperationCanceledException)
        {
        }
    }

    private void End(string message)
    {
        if (Interlocked.Exchange(ref _closed, 1) == 0)
        {
            _commands.Writer.TryComplete();
            _receive(new EngineEvent("disconnected", null, null, null, null, message, false));
        }
    }

    public void Dispose()
    {
        Interlocked.Exchange(ref _closed, 1);
        _stop.Cancel();
        _commands.Writer.TryComplete();
        try
        {
            if (!_process.HasExited)
                _process.Kill(entireProcessTree: true);
        }
        catch (InvalidOperationException)
        {
        }
        _process.Dispose();
        _stop.Dispose();
    }
}
