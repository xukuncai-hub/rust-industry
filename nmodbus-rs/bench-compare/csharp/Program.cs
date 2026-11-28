using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using NModbus;
using NModbus.Data;

// Apples-to-apples benchmark against NModbus 3.0.83.
//   local          -> NModbus client + NModbus TCP slave, loopback
//   client <port>  -> NModbus client against an already running server
internal static class Program
{
    private const int Warmup = 5_000;
    private const int Iterations = 30_000;

    private static void Main(string[] args)
    {
        var mode = args.Length > 0 ? args[0] : "local";
        if (mode == "local")
        {
            RunLocal();
        }
        else if (mode == "client")
        {
            RunClient(int.Parse(args[1]));
        }
        else
        {
            Console.Error.WriteLine("usage: nmodbus-cs-bench [local|client <port>]");
            Environment.Exit(2);
        }
    }

    private static void RunLocal()
    {
        var factory = new ModbusFactory();
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        var port = ((IPEndPoint)listener.LocalEndpoint).Port;

        var store = new DefaultSlaveDataStore();
        for (ushort i = 0; i < 16; i++)
        {
            store.HoldingRegisters.WritePoints(i, new[] { i });
        }

        var network = factory.CreateSlaveNetwork(listener);
        network.AddSlave(factory.CreateSlave(1, store));
        _ = network.ListenAsync();
        Thread.Sleep(200);

        using var client = new TcpClient { NoDelay = true };
        client.Connect(IPAddress.Loopback, port);
        var master = factory.CreateMaster(client);
        Benchmark(master, "NModbus 3.0.83 C# client + C# slave");

        GC.KeepAlive(network);
        listener.Stop();
    }

    private static void RunClient(int port)
    {
        var factory = new ModbusFactory();
        using var client = new TcpClient { NoDelay = true };
        client.Connect(IPAddress.Loopback, port);
        var master = factory.CreateMaster(client);
        Benchmark(master, "NModbus 3.0.83 C# client + Rust nmodbus-rs slave");
    }

    private static void Benchmark(IModbusMaster master, string label)
    {
        for (var i = 0; i < Warmup; i++)
        {
            master.ReadHoldingRegisters(1, 0, 16);
        }

        var latencies = new double[Iterations];
        var frequency = (double)Stopwatch.Frequency;
        var start = Stopwatch.GetTimestamp();

        for (var i = 0; i < Iterations; i++)
        {
            var begin = Stopwatch.GetTimestamp();
            var values = master.ReadHoldingRegisters(1, 0, 16);
            var end = Stopwatch.GetTimestamp();
            latencies[i] = (end - begin) * 1_000_000.0 / frequency;
            if (values.Length != 16)
            {
                throw new InvalidOperationException($"unexpected register count {values.Length}");
            }
        }

        var elapsed = (Stopwatch.GetTimestamp() - start) / frequency;
        Array.Sort(latencies);
        var mean = latencies.Average();
        var p50 = latencies[Iterations / 2];
        var p99 = latencies[(int)(Iterations * 0.99)];
        var max = latencies[^1];
        Console.WriteLine(
            $"{label}: {Iterations / elapsed:F0} ops/s | mean {mean:F1} us | p50 {p50:F1} us | p99 {p99:F1} us | max {max:F1} us");
    }
}