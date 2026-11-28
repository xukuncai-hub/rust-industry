using System.Diagnostics;
using S7.Net;

// S7.Net 0.20.0 client benchmark against an already running S7 server.
//   dotnet run -c Release -- <port>
var port = int.Parse(args[0]);
var plc = new Plc(CpuType.S71200, "127.0.0.1", port, 0, 1);
plc.Open();
Console.WriteLine($"S7.Net MaxPDU={plc.MaxPDUSize}");

BenchReads(plc);
BenchWrites(plc);
plc.Close();

static void BenchReads(Plc plc)
{
    for (var i = 0; i < 2_000; i++)
    {
        _ = (ushort)plc.Read(DataType.DataBlock, 1, 0, VarType.Word, 1, 0)!;
    }

    const int iterations = 20_000;
    var latencies = new double[iterations];
    var frequency = (double)Stopwatch.Frequency;
    var start = Stopwatch.GetTimestamp();
    for (var i = 0; i < iterations; i++)
    {
        var begin = Stopwatch.GetTimestamp();
        var value = (ushort)plc.Read(DataType.DataBlock, 1, 0, VarType.Word, 1, 0)!;
        latencies[i] = (Stopwatch.GetTimestamp() - begin) * 1_000_000.0 / frequency;
        if (value > 10_000) throw new Exception($"unexpected value {value}");
    }
    var elapsed = (Stopwatch.GetTimestamp() - start) / frequency;
    Report("S7.Net read word", iterations, elapsed, latencies);
}

static void BenchWrites(Plc plc)
{
    const int iterations = 10_000;
    var latencies = new double[iterations];
    var frequency = (double)Stopwatch.Frequency;
    var start = Stopwatch.GetTimestamp();
    for (var i = 0; i < iterations; i++)
    {
        var begin = Stopwatch.GetTimestamp();
        plc.Write(DataType.DataBlock, 1, 0, (ushort)i, -1);
        latencies[i] = (Stopwatch.GetTimestamp() - begin) * 1_000_000.0 / frequency;
    }
    var elapsed = (Stopwatch.GetTimestamp() - start) / frequency;
    Report("S7.Net write word", iterations, elapsed, latencies);
}

static void Report(string label, int iterations, double seconds, double[] latencies)
{
    Array.Sort(latencies);
    var mean = latencies.Average();
    var p50 = latencies[iterations / 2];
    var p99 = latencies[(int)(iterations * 0.99)];
    var max = latencies[^1];
    Console.WriteLine(
        $"{label}: {iterations / seconds:F0} ops/s | mean {mean:F1} us | p50 {p50:F1} us | p99 {p99:F1} us | max {max:F1} us");
}