// A plain Win32 button, and an announcement for screen readers through the provider that Windows itself has for its window: the way Blaze's toolbar does it.
using System;using System.Runtime.InteropServices;
public static class Notify{
 [DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern IntPtr CreateWindowExW(uint ex,string c,string t,uint s,int x,int y,int w,int h,IntPtr p,IntPtr id,IntPtr i,IntPtr l);
 [DllImport("uiautomationcore.dll")]static extern int UiaHostProviderFromHwnd(IntPtr h,out IntPtr p);
 [DllImport("uiautomationcore.dll")]static extern int UiaRaiseNotificationEvent(IntPtr p,int kind,int how,[MarshalAs(UnmanagedType.BStr)]string say,[MarshalAs(UnmanagedType.BStr)]string id);
 [DllImport("uiautomationcore.dll")]public static extern bool UiaClientsAreListening();
 public static IntPtr Button(IntPtr parent,string text,bool visible){return CreateWindowExW(0,"BUTTON",text,0x40010000u|(visible?0x10000000u:0),380,60,240,80,parent,(IntPtr)77,IntPtr.Zero,IntPtr.Zero);}
 public static string Say(IntPtr h,string words){IntPtr p;int a=UiaHostProviderFromHwnd(h,out p);if(a!=0||p==IntPtr.Zero)return "no provider "+a.ToString("X8");int r=UiaRaiseNotificationEvent(p,2,3,words,"BlazeToolbar");Marshal.Release(p);return "0x"+r.ToString("X8")+", somebody listens: "+UiaClientsAreListening();}
 // A text of Windows that's marked as a live region (LiveSetting: assertive) for screen readers, with no provider of its own. New words and one WinEvent, and it's read.
 [ComImport,Guid("6e26e776-04f0-495d-80e4-3330352e3169"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]interface IProps{[PreserveSig]int A();[PreserveSig]int B();[PreserveSig]int C();[PreserveSig]int SetHwndProp(IntPtr h,uint obj,uint child,Guid prop,[MarshalAs(UnmanagedType.Struct)]object v);}
 [ComImport,Guid("b5f8350b-0548-48b1-a6ee-88bd00b4a5e7")]class Props{}
 [DllImport("user32.dll")]static extern void NotifyWinEvent(uint e,IntPtr h,int o,int c);[DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern bool SetWindowTextW(IntPtr h,string t);
 public static IntPtr Live(IntPtr parent,out int r){var h=CreateWindowExW(0,"STATIC","",0x50000000u,2,2,1,1,parent,(IntPtr)78,IntPtr.Zero,IntPtr.Zero);r=((IProps)new Props()).SetHwndProp(h,0xFFFFFFFC,0,new Guid("c12bcd8e-2a8e-4950-8ae7-3625111d58eb"),2);return h;}
 public static void Words(IntPtr h,string t){SetWindowTextW(h,t);NotifyWinEvent(0x8019,h,-4,0);}
 // The same text in several ways that might keep it out of the way of somebody who walks through the window: never visible, or marked as no control and no content (IsControlElement, IsContentElement).
 [DllImport("user32.dll")]public static extern bool ShowWindow(IntPtr h,int how);[DllImport("user32.dll")]public static extern IntPtr SetFocus(IntPtr h);[DllImport("user32.dll")]public static extern bool DestroyWindow(IntPtr h);
 public static IntPtr Quiet(IntPtr parent,bool visible,bool marked,out string r){var h=CreateWindowExW(0,"STATIC","",0x40000000u|(visible?0x10000000u:0),2,2,1,1,parent,(IntPtr)79,IntPtr.Zero,IntPtr.Zero);var s=(IProps)new Props();r=s.SetHwndProp(h,0xFFFFFFFC,0,new Guid("c12bcd8e-2a8e-4950-8ae7-3625111d58eb"),2).ToString("X");
  if(marked)foreach(var g in new[]{"95f35085-abcc-4afd-a5f4-dbb46c230fdb","4bda64a8-f5d8-480b-8155-ef2e89adb672"})r+=" "+s.SetHwndProp(h,0xFFFFFFFC,0,new Guid(g),false).ToString("X");return h;}
 public static IntPtr At(IntPtr parent,string text,int x){return CreateWindowExW(0,"BUTTON",text,0x50010000u,x,60,240,80,parent,(IntPtr)77,IntPtr.Zero,IntPtr.Zero);}
}
