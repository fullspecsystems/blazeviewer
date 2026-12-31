// This PC's sound, off and on again.
using System;using System.Runtime.InteropServices;
[ComImport,Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]interface ISoundDevices{int N();[PreserveSig]int Default(int f,int r,out ISoundDevice d);}
[ComImport,Guid("D666063F-1587-4E43-81F1-B948E807363F"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]interface ISoundDevice{[PreserveSig]int Activate(ref Guid g,int c,IntPtr p,[MarshalAs(UnmanagedType.IUnknown)]out object o);}
[ComImport,Guid("5CDF2C82-841E-4546-9722-0CF74078229A"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]interface ISoundVolume{int a();int b();int c();int d(float f,Guid g);int e(float f,Guid g);int f(out float x);int g(out float x);int h(uint n,float f,Guid g);int i(uint n,float f,Guid g);int j(uint n,out float f);int k(uint n,out float f);[PreserveSig]int SetMute([MarshalAs(UnmanagedType.Bool)]bool m,ref Guid g);[PreserveSig]int GetMute([MarshalAs(UnmanagedType.Bool)]out bool m);}
public static class Sound{
 static ISoundVolume V(){ISoundDevice d;Marshal.ThrowExceptionForHR(((ISoundDevices)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")))).Default(0,1,out d));var g=typeof(ISoundVolume).GUID;object o;Marshal.ThrowExceptionForHR(d.Activate(ref g,23,IntPtr.Zero,out o));return (ISoundVolume)o;}
 public static bool Muted(){bool m;Marshal.ThrowExceptionForHR(V().GetMute(out m));return m;}
 public static void Mute(bool m){var g=Guid.Empty;Marshal.ThrowExceptionForHR(V().SetMute(m,ref g));}
}
