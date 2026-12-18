using HIDMaestro;

// Only the parent owns the anonymous pipes. An EOF, including a parent crash,
// disposes both devices. Keep the SDK's console output off the protocol pipe.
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
    if (input.ReadByte() != 'I') return 0;

    failure = (byte)'D';
    // Explicitly exclude the alternate USB/IP host controller on every OS.
    using var context = new HMContext(HMBackend.Umdf2);
    context.InstallDriver();
    failure = (byte)'K';
    using var keyboard = context.CreateController(keys, "macro.keyboard");
    if (!Ready(keyboard)) throw new InvalidOperationException("Keyboard unavailable");
    failure = (byte)'M';
    using var mouse = context.CreateController(buttons, "macro.mouse");
    if (!Ready(mouse)) throw new InvalidOperationException("Mouse unavailable");
    keyboard.SubmitKeyboard(HMKeyModifiers.None, []);
    mouse.SubmitMouse(default);
    reply.WriteByte((byte)'R');

    // A keyboard packet holds the modifier byte and 224 NKRO bits. A mouse
    // packet carries all five buttons. Acknowledge only after the SDK returns.
    failure = (byte)'E';
    Span<byte> report = stackalloc byte[29];
    Span<HMKey> usages = stackalloc HMKey[224];
    while (true)
    {
        int kind = input.ReadByte();
        if (kind < 0) return 0;
        if (kind == 1 && Ready(keyboard))
        {
            input.ReadExactly(report);
            int count = 0;
            for (int i = 0; i < 224; ++i)
                if ((report[1 + i / 8] & (1 << (i % 8))) != 0)
                    usages[count++] = (HMKey)i;
            keyboard.SubmitKeyboard((HMKeyModifiers)report[0], usages[..count]);
        }
        else if (kind == 2 && Ready(mouse))
        {
            int mask = input.ReadByte();
            if (mask is < 0 or > 31) throw new InvalidDataException();
            mouse.SubmitMouse(new HMMouseState { Buttons = (HMMouseButtons)mask });
        }
        else throw new InvalidDataException();
        reply.WriteByte((byte)'A');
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
