namespace DelphiScribe;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        using var mutex = new Mutex(true, @"Local\DelphiScribe.Windows", out bool first);
        if (!first)
        {
            MessageBox.Show("DelphiScribe is already running in the notification area.", "DelphiScribe");
            return;
        }

        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        using var session = new DictationApp();
        Application.Run(session);
    }
}
