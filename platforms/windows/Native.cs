using System.Runtime.InteropServices;

namespace DelphiScribe;

internal static class Native
{
    internal const int KeyboardHook = 13;
    internal const uint ForegroundEvent = 3;
    internal const uint OutOfContext = 0;
    internal const int F8 = 0x77;
    internal const int Escape = 0x1B;
    internal const int KeyInjected = 0x10;
    internal const uint MouseNoActivate = 3;
    internal const int HoverHitTest = 0x84;
    internal const int MouseActivate = 0x21;
    internal const int ShowNoActivate = 4;

    internal delegate nint KeyboardCallback(int code, nint message, nint data);
    internal delegate void WindowEventCallback(nint hook, uint @event, nint hwnd, int objectId, int childId, uint thread, uint time);

    [StructLayout(LayoutKind.Sequential)]
    internal struct KeyboardEvent
    {
        internal uint Key, ScanCode, Flags, Time;
        internal nuint Extra;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    internal static extern nint GetModuleHandle(string? module);

    [DllImport("user32.dll", SetLastError = true)]
    internal static extern nint SetWindowsHookEx(int hook, KeyboardCallback callback, nint module, uint thread);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool UnhookWindowsHookEx(nint handle);

    [DllImport("user32.dll")]
    internal static extern nint CallNextHookEx(nint hook, int code, nint message, nint data);

    [DllImport("user32.dll")]
    internal static extern nint SetWinEventHook(uint min, uint max, nint module, WindowEventCallback callback, uint process, uint thread, uint flags);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool UnhookWinEvent(nint hook);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool PostMessage(nint window, int message, nint param, nint data);

    [DllImport("user32.dll")]
    internal static extern short GetAsyncKeyState(int key);

    [DllImport("user32.dll")]
    internal static extern nint GetForegroundWindow();

    [DllImport("user32.dll")]
    internal static extern uint GetWindowThreadProcessId(nint window, out uint process);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool GetGUIThreadInfo(uint thread, ref GuiThreadInfo info);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool IsWindow(nint window);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool IsIconic(nint window);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool IsWindowVisible(nint window);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool GetWindowRect(nint window, out Rect rect);

    [DllImport("dwmapi.dll")]
    internal static extern int DwmGetWindowAttribute(nint window, uint attribute, out Rect rect, int bytes);

    [DllImport("user32.dll")]
    internal static extern uint GetDpiForWindow(nint window);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool SystemParametersInfo(uint action, uint parameter,
        [MarshalAs(UnmanagedType.Bool)] out bool value, uint flags);

    [DllImport("user32.dll", SetLastError = true)]
    internal static extern uint SendInput(uint count, [In] Input[] input, int size);

    [StructLayout(LayoutKind.Sequential)]
    internal struct GuiThreadInfo
    {
        internal uint Size, Flags;
        internal nint Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        internal Rect CaretRect;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct Rect
    {
        internal int Left, Top, Right, Bottom;

        internal readonly Rectangle ToRectangle() => Rectangle.FromLTRB(Left, Top, Right, Bottom);
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct Input
    {
        internal uint Type;
        internal InputData Data;
    }

    [StructLayout(LayoutKind.Explicit)]
    internal struct InputData
    {
        [FieldOffset(0)]
        internal KeyboardInput Keyboard;

        [FieldOffset(0)]
        internal MouseInput Mouse;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KeyboardInput
    {
        internal ushort Key, Scan;
        internal uint Flags, Time;
        internal nuint Extra;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct MouseInput
    {
        internal int X, Y;
        internal uint Data, Flags, Time;
        internal nuint Extra;
    }

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool ShowWindow(nint window, int command);

    [DllImport("user32.dll")]
    internal static extern nint GetDC(nint window);

    [DllImport("user32.dll")]
    internal static extern int ReleaseDC(nint window, nint dc);

    [DllImport("gdi32.dll")]
    internal static extern nint CreateCompatibleDC(nint dc);

    [DllImport("gdi32.dll")]
    internal static extern nint CreateDIBSection(nint dc, in BitmapInfo info, uint usage, out nint bits, nint section, uint offset);

    [DllImport("gdi32.dll")]
    internal static extern nint SelectObject(nint dc, nint obj);

    [DllImport("gdi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool DeleteObject(nint obj);

    [DllImport("gdi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool DeleteDC(nint dc);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool UpdateLayeredWindow(
        nint hwnd, nint destinationDevice, ref Point destination, ref Size size, nint sourceDevice,
        ref Point source, uint keyColor, ref BlendFunction blend, uint flags);

    [StructLayout(LayoutKind.Sequential)]
    internal struct BlendFunction
    {
        internal byte Operation, Flags, Alpha, Format;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct BitmapInfo
    {
        internal uint HeaderSize;
        internal int Width, Height;
        internal ushort Planes, BitCount;
        internal uint Compression, ImageSize;
        internal int XPixelsPerMeter, YPixelsPerMeter;
        internal uint UsedColors, ImportantColors;
    }
}

internal readonly record struct FocusTarget(nint Window, nint Control, uint Process)
{
    internal static FocusTarget? Read(nint window)
    {
        uint thread = Native.GetWindowThreadProcessId(window, out uint pid);
        if (window == 0 || thread == 0 || pid == Environment.ProcessId || Native.IsIconic(window))
            return null;

        var info = new Native.GuiThreadInfo { Size = (uint)Marshal.SizeOf<Native.GuiThreadInfo>() };
        const uint menuOrSizing = 0x1E;
        if (!Native.GetGUIThreadInfo(thread, ref info) || (info.Flags & menuOrSizing) != 0 || info.Focus == 0)
            return null;

        return new FocusTarget(window, info.Focus, pid);
    }

    internal bool MatchesCurrent()
    {
        return IsForegroundWindow() && Read(Window) == this;
    }

    internal bool IsForegroundWindow() =>
        Native.GetForegroundWindow() == Window && Native.IsWindow(Window) && !Native.IsIconic(Window) &&
        Native.GetWindowThreadProcessId(Window, out uint process) != 0 && process == Process;

    internal Rectangle Bounds()
    {
        const uint extendedFrameBounds = 9;
        if (Native.DwmGetWindowAttribute(Window, extendedFrameBounds, out Native.Rect frame, Marshal.SizeOf<Native.Rect>()) == 0)
            return frame.ToRectangle();
        return Native.GetWindowRect(Window, out frame) ? frame.ToRectangle() : Rectangle.Empty;
    }
}

internal static class TextInsertion
{
    internal static bool ModifierDown()
    {
        return new[] { 0x10, 0x11, 0x12, 0x5B, 0x5C }.Any(key => Native.GetAsyncKeyState(key) < 0);
    }

    internal static bool Insert(FocusTarget target, string text)
    {
        if (string.IsNullOrEmpty(text))
            return true;
        if (text.Any(char.IsControl) || ModifierDown() || !target.MatchesCurrent())
            return false;

        var input = new Native.Input[checked(text.Length * 2)];
        for (int index = 0; index < text.Length; index++)
        {
            input[index * 2] = UnicodeEvent(text[index], false);
            input[index * 2 + 1] = UnicodeEvent(text[index], true);
        }

        return target.MatchesCurrent() &&
            Native.SendInput((uint)input.Length, input, Marshal.SizeOf<Native.Input>()) == input.Length;
    }

    private static Native.Input UnicodeEvent(char value, bool release) => new()
    {
        Type = 1,
        Data = new Native.InputData
        {
            Keyboard = new Native.KeyboardInput
            {
                Scan = value,
                Flags = release ? 0x0006u : 0x0004u
            }
        }
    };
}
