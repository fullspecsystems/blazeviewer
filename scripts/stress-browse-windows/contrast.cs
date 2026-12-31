// Windows' contrast themes, switched the way its own Alt+Shift+PrtScn does, and whether a place on the screen has only such a theme's colours.
using System;using System.Collections.Generic;using System.Linq;using System.Runtime.InteropServices;
public static class Contrast{
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]struct H{public int size;public uint flags;public IntPtr scheme;}
 [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)]static extern bool SystemParametersInfoW(uint a,uint b,ref H h,uint f);
 [DllImport("user32.dll")]static extern int GetSysColor(int i);
 static H Now(){var h=new H{size=Marshal.SizeOf<H>()};SystemParametersInfoW(0x42,(uint)h.size,ref h,0);return h;}
 public static bool On(){return (Now().flags&1)!=0;}
 public static bool Set(bool on,string scheme){var h=Now();h.flags=on?h.flags|1u:h.flags&~1u;if(scheme!=null)h.scheme=Marshal.StringToHGlobalUni(scheme);return SystemParametersInfoW(0x43,(uint)h.size,ref h,3);}
 // Window, its text, highlight, its text, text that can't be used: 0xRRGGBB.
 public static int[] Theme(){return new[]{5,8,13,14,17}.Select(i=>{int c=GetSysColor(i);return (c&255)<<16|(c&0xFF00)|(c>>16)&255;}).ToArray();}
 [DllImport("user32.dll")]static extern IntPtr GetDC(IntPtr h);[DllImport("user32.dll")]static extern int ReleaseDC(IntPtr h,IntPtr d);[DllImport("gdi32.dll")]static extern bool BitBlt(IntPtr a,int x,int y,int w,int h,IntPtr b,int x2,int y2,uint op);
 [DllImport("gdi32.dll")]static extern IntPtr CreateCompatibleDC(IntPtr d);[DllImport("gdi32.dll")]static extern IntPtr SelectObject(IntPtr d,IntPtr o);[DllImport("gdi32.dll")]static extern bool DeleteObject(IntPtr o);[DllImport("gdi32.dll")]static extern bool DeleteDC(IntPtr d);
 [DllImport("gdi32.dll")]static extern IntPtr CreateDIBSection(IntPtr d,int[] bi,uint u,out IntPtr bits,IntPtr s,uint o);[DllImport("gdi32.dll")]static extern bool GdiFlush();
 public static int[] Take(int x,int y,int w,int h){var s=GetDC(IntPtr.Zero);var m=CreateCompatibleDC(s);IntPtr bits;var b=CreateDIBSection(s,new[]{40,w,-h,0x200001,0,0,0,0,0,0,0},0,out bits,IntPtr.Zero,0);var old=SelectObject(m,b);BitBlt(m,0,0,w,h,s,x,y,0x00CC0020);GdiFlush();var p=new int[w*h];Marshal.Copy(bits,p,0,p.Length);SelectObject(m,old);DeleteObject(b);DeleteDC(m);ReleaseDC(IntPtr.Zero,s);return p;}
 // A point is right if it's one of the colours or a mix of two of them, as at the edge of an icon. Gives "how many of how many", and the commonest others.
 public static string Others(int[] p,int[] t,int near){int bad=0;var n=new Dictionary<int,int>();foreach(int c0 in p){int c=c0&0xFFFFFF;if(Fits(c,t,near))continue;bad++;int k;n.TryGetValue(c,out k);n[c]=k+1;}
  return bad+" of "+p.Length+" points"+(bad>0?": "+string.Join(", ",n.OrderByDescending(e=>e.Value).Take(4).Select(e=>e.Key.ToString("X6")+" x"+e.Value)):"");}
 static readonly Dictionary<int,bool> known=new Dictionary<int,bool>();static string of="";
 static bool Fits(int c,int[] t,int near){var key=string.Join(",",t)+near;if(key!=of){known.Clear();of=key;}bool r;if(known.TryGetValue(c,out r))return r;double best=1e9;foreach(int a in t)foreach(int b in t){double[] A=V(a),B=V(b),C=V(c);double l=0,d=0;for(int i=0;i<3;i++){l+=(B[i]-A[i])*(B[i]-A[i]);d+=(C[i]-A[i])*(B[i]-A[i]);}double q=l==0?0:Math.Max(0,Math.Min(1,d/l)),e=0;for(int i=0;i<3;i++){double z=C[i]-A[i]-q*(B[i]-A[i]);e+=z*z;}best=Math.Min(best,Math.Sqrt(e));}return known[c]=best<=near;}
 // How well what's drawn stands out from what it's drawn on: the commonest colour, and the one furthest from it that is there more than a few times. WCAG asks for 3 with icons.
 public static double Stands(int[] p){var n=new Dictionary<int,int>();foreach(int c0 in p){int c=c0&0xFFFFFF,k;n.TryGetValue(c,out k);n[c]=k+1;}double back=Light(n.OrderByDescending(e=>e.Value).First().Key),best=1;foreach(var e in n)if(e.Value>5){double l=Light(e.Key);best=Math.Max(best,(Math.Max(l,back)+.05)/(Math.Min(l,back)+.05));}return Math.Round(best,1);}
 static double Light(int c){Func<int,double> f=v=>{double x=(v&255)/255.0;return x<=.04045?x/12.92:Math.Pow((x+.055)/1.055,2.4);};return .2126*f(c>>16)+.7152*f(c>>8)+.0722*f(c);}
 static double[] V(int c){return new double[]{c>>16&255,c>>8&255,c&255};}
}
