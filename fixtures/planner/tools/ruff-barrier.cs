// Case-scoped native runner barrier for concurrent verification fixtures.
// Compiled once per case into <scratch>/.../tool-root/ruff.exe via the Windows
// built-in C# compiler; it only controls scheduling and forwards exact argv,
// stdout, stderr, and exit status to the caller-owned real ruff executable.
using System;
using System.Diagnostics;
using System.IO;
using System.Threading;

public static class ReplayRuffBarrier
{
    private const string BarrierDir = "__BARRIER_DIR__";
    private const string RealRuff = "__REAL_RUFF__";
    private const int TimeoutMs = 30000;

    public static int Main(string[] args)
    {
        int sequence = NextSequence();
        string entered = Path.Combine(BarrierDir, "entered-" + sequence + ".txt");
        File.WriteAllText(entered, Process.GetCurrentProcess().Id.ToString());

        string arm = Path.Combine(BarrierDir, "arm-pause");
        bool shouldPause = false;
        if (File.Exists(arm))
        {
            try
            {
                File.Move(arm, Path.Combine(BarrierDir, "armed-" + sequence + ".flag"));
                shouldPause = true;
            }
            catch (IOException)
            {
            }
        }
        if (shouldPause)
        {
            string release = Path.Combine(BarrierDir, "release-" + sequence);
            var sw = Stopwatch.StartNew();
            while (!File.Exists(release) && sw.ElapsedMilliseconds < TimeoutMs)
            {
                Thread.Sleep(10);
            }
            if (!File.Exists(release))
            {
                File.WriteAllText(Path.Combine(BarrierDir, "barrier-timeout"), "1");
                return 99;
            }
        }

        var psi = new ProcessStartInfo(RealRuff);
        psi.UseShellExecute = false;
        psi.RedirectStandardOutput = true;
        psi.RedirectStandardError = true;
        psi.Arguments = JoinArgs(args);
        using (var proc = Process.Start(psi))
        {
            string stdout = proc.StandardOutput.ReadToEnd();
            string stderr = proc.StandardError.ReadToEnd();
            proc.WaitForExit();
            Console.Out.Write(stdout);
            Console.Error.Write(stderr);
            return proc.ExitCode;
        }
    }

    private static string JoinArgs(string[] args)
    {
        var sb = new System.Text.StringBuilder();
        for (int i = 0; i < args.Length; i++)
        {
            if (i > 0) sb.Append(' ');
            string arg = args[i];
            if (arg.IndexOfAny(new char[] { ' ', '\t', '"' }) < 0)
            {
                sb.Append(arg);
            }
            else
            {
                sb.Append('"').Append(arg.Replace("\\", "\\\\").Replace("\"", "\\\"")).Append('"');
            }
        }
        return sb.ToString();
    }

    private static int NextSequence()
    {
        string dir = Path.Combine(BarrierDir, "seq");
        Directory.CreateDirectory(dir);
        for (int i = 1; i <= 32; i++)
        {
            try
            {
                using (var stream = new FileStream(Path.Combine(dir, i + ".flag"), FileMode.CreateNew, FileAccess.Write))
                {
                    return i;
                }
            }
            catch (IOException)
            {
            }
        }
        return 32;
    }
}
