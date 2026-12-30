using System;using System.Collections.Generic;using System.Diagnostics;using System.Linq;using System.Runtime.InteropServices;using System.Text;using System.Threading;
// Samples one thread's call stack in a process of ours (ARM64), with the pdb beside the exe.
public static class Sampler{
[DllImport("kernel32.dll")]static extern IntPtr OpenThread(uint a,bool i,uint id);[DllImport("kernel32.dll")]static extern uint SuspendThread(IntPtr h);[DllImport("kernel32.dll")]static extern uint ResumeThread(IntPtr h);[DllImport("kernel32.dll")]static extern bool GetThreadContext(IntPtr h,IntPtr c);[DllImport("kernel32.dll")]static extern bool CloseHandle(IntPtr h);
[DllImport("dbghelp.dll",CharSet=CharSet.Unicode)]static extern bool SymInitializeW(IntPtr p,string path,bool inv);[DllImport("dbghelp.dll")]static extern uint SymSetOptions(uint o);[DllImport("dbghelp.dll")]static extern bool SymCleanup(IntPtr p);
[DllImport("dbghelp.dll")]static extern bool StackWalk64(uint m,IntPtr p,IntPtr t,IntPtr f,IntPtr c,IntPtr rd,IntPtr ft,IntPtr mb,IntPtr tr);
[DllImport("dbghelp.dll")]static extern bool SymFromAddrW(IntPtr p,ulong a,out ulong d,IntPtr s);
static string Name(IntPtr p,ulong a){var b=Marshal.AllocHGlobal(2200);for(int i=0;i<2200;i+=8)Marshal.WriteInt64(b,i,0);Marshal.WriteInt32(b,0,88);Marshal.WriteInt32(b,80,1000);ulong d;string s=SymFromAddrW(p,a,out d,b)?Marshal.PtrToStringUni(b+84)+"+0x"+d.ToString("x"):"0x"+a.ToString("x");Marshal.FreeHGlobal(b);return s;}
public static List<string> Run(Process pr,uint tid,int samples,int gap,int full){var o=new List<string>();var lib=NativeLibrary.Load("dbghelp.dll");var ft=NativeLibrary.GetExport(lib,"SymFunctionTableAccess64");var mb=NativeLibrary.GetExport(lib,"SymGetModuleBase64");
 var p=pr.Handle;SymSetOptions(0x12);if(!SymInitializeW(p,System.IO.Path.GetDirectoryName(pr.MainModule.FileName),true))o.Add("SymInitialize failed "+Marshal.GetLastWin32Error());
 var t=OpenThread(0x1FFFFF,false,tid);var raw=Marshal.AllocHGlobal(2048);var c=(IntPtr)(((long)raw+15)&~15L);var f=Marshal.AllocHGlobal(512);var count=new Dictionary<string,int>();var tops=new Dictionary<string,int>();
 for(int n=0;n<samples;n++){for(int i=0;i<912;i+=8)Marshal.WriteInt64(c,i,0);for(int i=0;i<512;i+=8)Marshal.WriteInt64(f,i,0);Marshal.WriteInt32(c,0,0x400007);SuspendThread(t);var pcs=new List<ulong>();
  if(GetThreadContext(t,c)){Marshal.WriteInt64(f,0,Marshal.ReadInt64(c,264));Marshal.WriteInt32(f,12,3);Marshal.WriteInt64(f,32,Marshal.ReadInt64(c,240));Marshal.WriteInt32(f,44,3);Marshal.WriteInt64(f,48,Marshal.ReadInt64(c,256));Marshal.WriteInt32(f,60,3);
   while(pcs.Count<80&&StackWalk64(0xAA64,p,t,f,c,IntPtr.Zero,ft,mb,IntPtr.Zero)){var a=(ulong)Marshal.ReadInt64(f,0);if(a==0)break;pcs.Add(a);}}
  ResumeThread(t);var names=pcs.Select(a=>Name(p,a)).ToList();if(n<full){o.Add("--- sample "+n);o.AddRange(names.Take(45));}
  foreach(var s in names.Select(x=>x.Split('+')[0]).Distinct()){count.TryGetValue(s,out var k);count[s]=k+1;}if(names.Count>0){var s=names[0].Split('+')[0];tops.TryGetValue(s,out var k);tops[s]=k+1;}Thread.Sleep(gap);}
 o.Add("=== in how many of "+samples+" samples");o.AddRange(count.OrderByDescending(x=>x.Value).Take(60).Select(x=>x.Value+"  "+x.Key));o.Add("=== at the top");o.AddRange(tops.OrderByDescending(x=>x.Value).Take(8).Select(x=>x.Value+"  "+x.Key));SymCleanup(p);CloseHandle(t);return o;}}
