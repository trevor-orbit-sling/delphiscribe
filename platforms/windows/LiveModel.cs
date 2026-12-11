using System.Net.Http;
using System.Security.Cryptography;
using System.Text.Json;

namespace DelphiScribe;

internal sealed record LiveModel(string Filename, Uri Url, long Bytes, string Sha256)
{
    private static readonly HttpClient Client = new() { Timeout = TimeSpan.FromMinutes(45) };

    internal static LiveModel Bundled()
    {
        using var stream = typeof(LiveModel).Assembly.GetManifestResourceStream("DelphiScribe.live-english.json")
            ?? throw new InvalidDataException("The speech model catalog is missing.");
        return JsonSerializer.Deserialize<LiveModel>(stream, new JsonSerializerOptions(JsonSerializerDefaults.Web))
            ?? throw new InvalidDataException("The speech model catalog is unavailable.");
    }

    internal async Task<bool> VerifyAsync(string path, CancellationToken token)
    {
        using var file = File.OpenRead(path);
        if (file.Length != Bytes) return false;
        byte[] hash = await SHA256.HashDataAsync(file, token).ConfigureAwait(false);
        return Convert.ToHexString(hash).Equals(Sha256, StringComparison.OrdinalIgnoreCase);
    }

    internal async Task InstallAsync(string destination, IProgress<int> progress, CancellationToken token)
    {
        string folder = Path.GetDirectoryName(destination)!;
        Directory.CreateDirectory(folder);
        string partial = Path.Combine(folder, Guid.NewGuid().ToString("N") + ".partial");
        try
        {
            using var response = await Client.GetAsync(Url, HttpCompletionOption.ResponseHeadersRead, token).ConfigureAwait(false);
            response.EnsureSuccessStatusCode();
            using var source = await response.Content.ReadAsStreamAsync(token).ConfigureAwait(false);
            await using (var file = new FileStream(partial, FileMode.CreateNew, FileAccess.Write, FileShare.None, 65536, true))
            {
                byte[] buffer = new byte[131072];
                int lastPercent = -1;
                int read;
                while ((read = await source.ReadAsync(buffer, token).ConfigureAwait(false)) > 0)
                {
                    if (file.Position + read > Bytes) throw new InvalidDataException("Unexpected model size.");
                    await file.WriteAsync(buffer.AsMemory(0, read), token).ConfigureAwait(false);
                    int percent = (int)(file.Position * 100 / Bytes);
                    if (percent != lastPercent) progress.Report(percent);
                    lastPercent = percent;
                }
            }
            progress.Report(100);
            if (!await VerifyAsync(partial, token).ConfigureAwait(false))
                throw new InvalidDataException("Model verification failed.");
            token.ThrowIfCancellationRequested();
            File.Move(partial, destination, overwrite: true);
        }
        finally
        {
            File.Delete(partial);
        }
    }
}
