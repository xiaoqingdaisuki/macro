using HIDMaestro;
using System.Runtime.InteropServices;

// Only the parent owns the anonymous pipes. An EOF, including a parent crash,
// disposes both devices. Keep the SDK's console output off the protocol pipe.
[DllImport("kernel32.dll")]
static extern int SetEvent(nint handle);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
static extern int MessageBoxW(nint owner, string text, string title, uint flags);

using var input = Console.OpenStandardInput();
using var reply = Console.OpenStandardOutput();
Console.SetOut(TextWriter.Null);

static HMProfile Profile(string type, ushort product, HidDescriptorBuilder descriptor)
{
    string name = $"Macro Virtual {type}";
    return new HMProfileBuilder()
        .Id($"macro-{type}").Name(name).ProductString(name)
        .Vendor("Macro").ManufacturerString("Macro")
        .Vid(0xBEEF).Pid(product).Type(type)
        .FromDescriptorBuilder(descriptor).Build();
}

static bool Ready(HMController device) =>
    device.Backend == HMBackend.Umdf2 && device.DeliversEveryReport && device.ReleasesOnConsumerExit;

byte failure = (byte)'E';
try
{
    var keys = Profile("keyboard", 0x4D01, new HidDescriptorBuilder().KeyboardNkro());
    var buttons = Profile("mouse", 0x4D02, new HidDescriptorBuilder().Mouse());
    reply.WriteByte((byte)'P');
    int init = input.ReadByte();
    // A cleanup-only process must never install the driver or create devices.
    if (init == 'U')
        return HMUninstall.Run().Status switch
        {
            HMUninstallStatus.Removed => 0,
            HMUninstallStatus.Blocked => 2,
            HMUninstallStatus.RemovedRestartPending => 3,
            _ => 1
        };
    if (init != 'I' && init != 'B') return 0;
    Span<byte> handle = stackalloc byte[8];
    input.ReadExactly(handle);
    nint ack = (nint)BitConverter.ToInt64(handle);

    failure = (byte)'D';
    // Explicitly exclude the alternate USB/IP host controller on every OS.
    using var context = new HMContext(HMBackend.Umdf2);
    if (!context.IsDriverInstalled && MessageBoxW(0,
        "允许安装 HIDMaestro 共享驱动并将本机签名证书加入受信任根和受信任发布者吗？\n取消后本次使用系统输入。",
        "老情按键 · 首次安装", 0x00010021) != 1)
    {
        reply.WriteByte((byte)'N');
        return 0;
    }
    context.InstallDriver();
    failure = (byte)'K';
    using var keyboard = context.CreateController(keys, "macro.keyboard");
    if (!Ready(keyboard)) throw new InvalidOperationException("Keyboard unavailable");
    // HMContext owns its controllers and disposes the optional mouse on exit.
    HMController? mouse = null;
    void EnsureMouse()
    {
        if (mouse != null) return;
        mouse = context.CreateController(buttons, "macro.mouse");
        if (!Ready(mouse)) throw new InvalidOperationException("Mouse unavailable");
        mouse.SubmitMouse(default);
    }
    Span<byte> packet = stackalloc byte[30];
    packet.Clear();
    keyboard.SubmitRawReport(packet[1..]);
    failure = (byte)'M';
    if (init == 'B') EnsureMouse();
    // Drop transient deployment/descriptor buffers once, before playback.
    GC.Collect(GC.MaxGeneration, GCCollectionMode.Aggressive, true, true);
    reply.WriteByte((byte)'R');

    // A keyboard packet holds the modifier byte and 224 NKRO bits. A mouse
    // packet carries all five buttons. Acknowledge only after the SDK returns.
    failure = (byte)'E';
    while (true)
    {
        // Only one report is outstanding, so one read normally suffices.
        int read = input.Read(packet);
        if (read == 0) return 0;
        int kind = packet[0];
        int size = kind == 1 ? 30 : 2;
        if (read > size) throw new InvalidDataException();
        if (read < size) input.ReadExactly(packet[read..size]);
        if (kind == 1 && Ready(keyboard))
        {
            // KeyboardNkro has no report ID. Rust already packs its exact
            // 29-byte layout. The SDK still handles delivery and exit release.
            keyboard.SubmitRawReport(packet[1..]);
        }
        else if (kind == 'M') EnsureMouse();
        else if (kind == 2 && mouse != null && Ready(mouse))
        {
            int mask = packet[1];
            if (mask > 31) throw new InvalidDataException();
            mouse.SubmitMouse(new HMMouseState { Buttons = (HMMouseButtons)mask });
        }
        else throw new InvalidDataException();
        if (SetEvent(ack) == 0) return 1;
    }
}
catch (Exception ex)
{
    Console.Error.WriteLine(ex.Message);
    byte code = ex switch
    {
        HMDriverSigningException => (byte)'S',
        UnauthorizedAccessException => (byte)'U',
        _ => failure
    };
    try { reply.WriteByte(code); }
    catch (IOException) { /* Parent has already exited. */ }
    return 1;
}
