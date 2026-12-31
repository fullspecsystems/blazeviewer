// A small cloud drive of our own, through Windows' Cloud Files (cldapi.dll), as OneDrive uses it: folders and files that are only names here, and a list of everything that somebody asks to be fetched.
// Nothing is ever fetched: whoever asks waits until Windows gives up. Registered for one made-up folder only, and taken away again with Remove.
using System;using System.Collections.Generic;using System.Runtime.InteropServices;
public static class Cloud{
 [StructLayout(LayoutKind.Sequential)]struct Reg{public uint Size;public IntPtr Name;public IntPtr Version;public IntPtr Id;public uint IdLength;public IntPtr FileId;public uint FileIdLength;public Guid Provider;}
 [StructLayout(LayoutKind.Sequential)]struct Policies{public uint Size;public ushort Hydration,HydrationMore,Population,PopulationMore;public uint InSync,HardLink,Manage;}
 [StructLayout(LayoutKind.Sequential)]struct Place{public IntPtr Name;public long Made,Read,Written,Changed;public uint Attributes;public uint Pad;public long Size;public IntPtr Id;public uint IdLength;public uint Flags;public int Result;public uint Pad2;public long Usn;}
 [StructLayout(LayoutKind.Sequential)]struct Row{public int Type;public IntPtr Call;}
 delegate void Called(IntPtr info,IntPtr parameters);
 [DllImport("cldapi.dll",CharSet=CharSet.Unicode)]static extern int CfRegisterSyncRoot(string path,ref Reg r,ref Policies p,uint flags);
 [DllImport("cldapi.dll",CharSet=CharSet.Unicode)]static extern int CfUnregisterSyncRoot(string path);
 [DllImport("cldapi.dll",CharSet=CharSet.Unicode)]static extern int CfConnectSyncRoot(string path,[In]Row[] table,IntPtr context,uint flags,out long key);
 [DllImport("cldapi.dll")]static extern int CfDisconnectSyncRoot(long key);
 [DllImport("cldapi.dll",CharSet=CharSet.Unicode)]static extern int CfCreatePlaceholders(string dir,[In,Out]Place[] all,uint count,uint flags,out uint done);
 static long key; static string root; static Called data,places; public static readonly List<string> Asked=new List<string>();
 static void Ok(int hr,string what){if(hr<0)throw new Exception(what+": 0x"+hr.ToString("X8")+" "+Marshal.GetExceptionForHR(hr).Message);}
 // CF_CALLBACK_INFO on 64 bit: the path in the drive at 104, the program that asks at 136 (its number at 4, its file at 8).
 static void Say(string what,IntPtr i){string who="?";var p=Marshal.ReadIntPtr(i,136);if(p!=IntPtr.Zero)who=Marshal.ReadInt32(p,4)+" "+System.IO.Path.GetFileName(Marshal.PtrToStringUni(Marshal.ReadIntPtr(p,8)));lock(Asked)Asked.Add(what+" | "+Marshal.PtrToStringUni(Marshal.ReadIntPtr(i,104))+" | "+who);}
 public static void Make(string at){root=at;var id=Marshal.StringToHGlobalUni("test");var r=new Reg{Name=Marshal.StringToHGlobalUni("Blaze browse tests"),Version=Marshal.StringToHGlobalUni("1"),Id=id,IdLength=8,Provider=new Guid("6b1c5b0e-3c0f-4a55-9f0e-1a2b3c4d5e6f")};r.Size=(uint)Marshal.SizeOf(typeof(Reg));
  var p=new Policies{Hydration=2,Population=2};p.Size=(uint)Marshal.SizeOf(typeof(Policies));Ok(CfRegisterSyncRoot(at,ref r,ref p,2),"register");
  data=(i,x)=>Say("a file's contents",i);places=(i,x)=>Say("what's in a folder",i);var t=new[]{new Row{Type=0,Call=Marshal.GetFunctionPointerForDelegate(data)},new Row{Type=3,Call=Marshal.GetFunctionPointerForDelegate(places)},new Row{Type=-1}};Ok(CfConnectSyncRoot(at,t,IntPtr.Zero,2|4,out key),"connect");}
 // A file (size) or a folder (-1: nobody has looked into it yet, -2: all that's in it is known here).
 public static void Add(string dir,string name,long size){long now=DateTime.UtcNow.ToFileTimeUtc();var a=new[]{new Place{Name=Marshal.StringToHGlobalUni(name),Made=now,Read=now,Written=now,Changed=now,Attributes=size<0?0x10u:0x80u,Size=Math.Max(size,0),Id=Marshal.StringToHGlobalUni("test"),IdLength=8,Flags=size==-2?3u:2u}};uint n;Ok(CfCreatePlaceholders(dir,a,1,0,out n),"placeholder "+name);Ok(a[0].Result,"placeholder "+name);}
 public static string[] Said(){lock(Asked)return Asked.ToArray();}
 public static void Remove(){if(key!=0){CfDisconnectSyncRoot(key);key=0;}if(root!=null)Forget(root);}
 public static void Forget(string at){Ok(CfUnregisterSyncRoot(at),"unregister");}
}
