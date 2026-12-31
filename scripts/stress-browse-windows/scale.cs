using System;using System.Runtime.InteropServices;
public static class Sc{[DllImport("user32")]public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr v);[StructLayout(LayoutKind.Sequential)]public struct H{public int type;public int size;public uint lo;public int hi;public uint id;}
[StructLayout(LayoutKind.Sequential)]public struct G{public H h;public int min,cur,max;}[StructLayout(LayoutKind.Sequential)]public struct S{public H h;public int rel;}
[DllImport("user32")]static extern int GetDisplayConfigBufferSizes(uint f,out uint p,out uint m);[DllImport("user32")]static extern int QueryDisplayConfig(uint f,ref uint p,byte[] pa,ref uint m,byte[] mo,IntPtr z);
[DllImport("user32")]static extern int DisplayConfigGetDeviceInfo(ref G g);[DllImport("user32")]static extern int DisplayConfigSetDeviceInfo(ref S s);
static int[] V={100,125,150,175,200,225,250,300,350,400,450,500};
static H Head(int type,int size){uint p,m;GetDisplayConfigBufferSizes(2,out p,out m);var pa=new byte[72*p];var mo=new byte[64*m];int e=QueryDisplayConfig(2,ref p,pa,ref m,mo,IntPtr.Zero);if(e!=0||p==0)throw new Exception("no display "+e);return new H{type=type,size=size,lo=BitConverter.ToUInt32(pa,0),hi=BitConverter.ToInt32(pa,4),id=BitConverter.ToUInt32(pa,8)};}
public static string Get(){var g=new G{h=Head(-3,32)};int e=DisplayConfigGetDeviceInfo(ref g);if(e!=0)return "error "+e;int rec=-g.min;return V[rec+g.cur]+" % (recommended "+V[rec]+" %, up to "+V[Math.Min(V.Length-1,rec+g.max)]+" %)";}
public static string Set(int to){var g=new G{h=Head(-3,32)};int e=DisplayConfigGetDeviceInfo(ref g);if(e!=0)return "error "+e;int at=Array.IndexOf(V,to);if(at<0)return "no such scale";var s=new S{h=Head(-4,24),rel=at+g.min};e=DisplayConfigSetDeviceInfo(ref s);return e==0?"set":"error "+e;}}
