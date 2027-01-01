using System;using System.Text;using System.Collections.Generic;using System.Runtime.InteropServices;
public static class B{
[StructLayout(LayoutKind.Sequential)]public struct RECT{public int L,T,R,B;}
[DllImport("user32.dll")]public static extern uint GetClipboardSequenceNumber();
[DllImport("user32.dll")]static extern bool GetLastInputInfo(uint[] i);
// When somebody last used the mouse or the keyboard. Posted messages don't count.
public static uint LastInput(){ var i=new uint[]{8,0}; return GetLastInputInfo(i)?i[1]:0; }
[DllImport("user32.dll")]static extern short GetAsyncKeyState(int k);[DllImport("user32.dll")]static extern bool GetCursorPos(int[] p);
// Has Alt gone down since the last time this was asked? No other key is looked at.
public static bool AltTapped(){bool a=GetAsyncKeyState(0x12)!=0,l=GetAsyncKeyState(0xA4)!=0,r=GetAsyncKeyState(0xA5)!=0;return a||l||r;}
public static int Front(){uint p;GetWindowThreadProcessId(GetForegroundWindow(),out p);return (int)p;}
public static string Mouse(){ var p=new int[2]; GetCursorPos(p); return p[0]+","+p[1]; }
// A click on something that Blaze draws itself. The real pointer is somewhere else, so after a move Windows says that it left, and a press that comes after
// that is lost, or counts as one on the photo. Many moves right before it bring the pointer back in time.
public static void Tap(IntPtr h,int x,int y){for(int i=1;i<=8;i++){Post(h,0x200,0,XY(x+i%2,y));System.Threading.Thread.Sleep(5);}long at=XY(x,y);Post(h,0x200,0,at);Post(h,0x201,1,at);Post(h,0x202,0,at);}
[DllImport("user32.dll")]static extern bool ClientToScreen(IntPtr h,int[] p);
// Where a window's inside begins on the screen.
public static int[] Inside(IntPtr h){var p=new int[2];ClientToScreen(h,p);return p;}
[StructLayout(LayoutKind.Sequential)]public struct GTI{public int cb;public uint flags;public IntPtr active,focus,capture,menuOwner,moveSize,caret;public RECT rc;}
delegate bool EF(IntPtr h,IntPtr l);
[DllImport("user32.dll")]static extern bool EnumWindows(EF f,IntPtr l);
[DllImport("user32.dll")]static extern bool EnumChildWindows(IntPtr p,EF f,IntPtr l);
[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
[DllImport("user32.dll")]public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll",EntryPoint="GetWindowLongW")]public static extern int GetWindowLong(IntPtr h,int i);
[DllImport("user32.dll")]public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern short VkKeyScanW(char c);
[DllImport("user32.dll")]public static extern bool IsWindow(IntPtr h);
[DllImport("user32.dll")]static extern IntPtr GetDC(IntPtr h);[DllImport("user32.dll")]static extern int ReleaseDC(IntPtr h,IntPtr d);[DllImport("gdi32.dll")]static extern bool BitBlt(IntPtr a,int x,int y,int w,int h,IntPtr b,int x2,int y2,uint op);
[DllImport("user32.dll")]public static extern bool RedrawWindow(IntPtr h,IntPtr r,IntPtr g,uint f);
// What the window shows now, without asking it to draw (PrintWindow may).
public static void Copy(IntPtr h,IntPtr to,int w,int t){var d=GetDC(h);BitBlt(to,0,0,w,t,d,0,0,0x00CC0020);ReleaseDC(h,d);}
[DllImport("user32.dll")]public static extern bool IsWindowEnabled(IntPtr h);
[DllImport("user32.dll")]public static extern bool GetClientRect(IntPtr h,out RECT r);
[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out RECT r);
[DllImport("user32.dll")]public static extern int GetDlgCtrlID(IntPtr h);
[DllImport("user32.dll")]public static extern IntPtr GetParent(IntPtr h);
[DllImport("user32.dll")]public static extern bool SetWindowPos(IntPtr h,IntPtr a,int x,int y,int w,int t,uint f);
[DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern int GetClassNameW(IntPtr h,StringBuilder s,int n);
[DllImport("user32.dll")]public static extern bool PostMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
[DllImport("user32.dll")]static extern IntPtr SendMessageTimeoutW(IntPtr h,uint m,IntPtr w,IntPtr l,uint f,uint ms,out IntPtr r);
[DllImport("user32.dll",CharSet=CharSet.Unicode,EntryPoint="SendMessageTimeoutW")]static extern IntPtr SendText(IntPtr h,uint m,IntPtr w,string l,uint f,uint ms,out IntPtr r);
[DllImport("user32.dll",CharSet=CharSet.Unicode,EntryPoint="SendMessageTimeoutW")]static extern IntPtr GetText(IntPtr h,uint m,IntPtr w,StringBuilder l,uint f,uint ms,out IntPtr r);
[DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern int GetMenuStringW(IntPtr m,uint i,StringBuilder s,int n,uint f);
[DllImport("user32.dll")]static extern int GetMenuItemCount(IntPtr m);
[DllImport("user32.dll")]static extern bool GetGUIThreadInfo(uint t,ref GTI g);
[DllImport("user32.dll")]public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint f);
[DllImport("user32.dll")]public static extern bool SetProcessDpiAwarenessContext(IntPtr v);[DllImport("user32.dll")]public static extern uint GetDpiForWindow(IntPtr h);
[DllImport("user32.dll")]public static extern uint GetGuiResources(IntPtr p,uint f);
[DllImport("kernel32.dll")]static extern IntPtr OpenProcess(uint a,bool i,uint p);
[DllImport("kernel32.dll")]static extern IntPtr VirtualAllocEx(IntPtr p,IntPtr a,IntPtr n,uint t,uint x);
[DllImport("kernel32.dll")]static extern bool ReadProcessMemory(IntPtr p,IntPtr a,byte[] b,IntPtr n,out IntPtr r);
[DllImport("kernel32.dll")]static extern bool WriteProcessMemory(IntPtr p,IntPtr a,byte[] b,IntPtr n,out IntPtr r);
static IntPtr hp,mem;
public static void Open(uint pid){hp=OpenProcess(0x438,false,pid);mem=VirtualAllocEx(hp,IntPtr.Zero,(IntPtr)8192,0x3000,4);}
public static string Cls(IntPtr h){var c=new StringBuilder(200);GetClassNameW(h,c,200);return c.ToString();}
public static List<IntPtr> Tops(uint pid){var l=new List<IntPtr>();EnumWindows((h,x)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h))l.Add(h);return true;},IntPtr.Zero);return l;}
public static List<IntPtr> Kids(IntPtr w){var l=new List<IntPtr>();EnumChildWindows(w,(h,x)=>{l.Add(h);return true;},IntPtr.Zero);return l;}
public static IntPtr Top(uint pid,string cls){foreach(var h in Tops(pid))if(Cls(h)==cls)return h;return IntPtr.Zero;}
public static IntPtr Kid(IntPtr w,string cls,bool vis){foreach(var h in Kids(w))if(Cls(h)==cls&&(!vis||IsWindowVisible(h)))return h;return IntPtr.Zero;}
public static long Send(IntPtr h,uint m,long w,long l,uint ms=3000){IntPtr r;if(SendMessageTimeoutW(h,m,(IntPtr)w,(IntPtr)l,2,ms,out r)==IntPtr.Zero)return long.MinValue;return (long)r;}
public static bool Alive(IntPtr h,uint ms){IntPtr r;return SendMessageTimeoutW(h,0,IntPtr.Zero,IntPtr.Zero,2,ms,out r)!=IntPtr.Zero;}
public static void Post(IntPtr h,uint m,long w,long l){PostMessageW(h,m,(IntPtr)w,(IntPtr)l);}
public static long XY(int x,int y){return ((long)(y&0xFFFF)<<16)|(long)(x&0xFFFF);}
public static void SetText(IntPtr h,string s){IntPtr r;SendText(h,0xC,IntPtr.Zero,s,2,3000,out r);}
public static string Text(IntPtr h){IntPtr r;var b=new StringBuilder(1024);GetText(h,0xD,(IntPtr)1024,b,2,3000,out r);return b.ToString();}
public static void Click(IntPtr h,int x,int y,int keys=0){Post(h,0x201,1|keys,XY(x,y));Post(h,0x202,keys,XY(x,y));}
public static void Dbl(IntPtr h,int x,int y){Click(h,x,y);Post(h,0x203,1,XY(x,y));Post(h,0x202,0,XY(x,y));}
[DllImport("user32.dll")]static extern uint MapVirtualKeyW(uint c,uint t);
// with the scan code and the extended bit, as a keyboard has them: winit goes by those
public static long Lp(int vk){long l=1|((long)(MapVirtualKeyW((uint)vk,0)&0xFF)<<16);if((vk>=0x21&&vk<=0x28)||vk==0x2D||vk==0x2E)l|=1L<<24;return l;}
public static void Down(IntPtr h,int vk,bool again){Post(h,0x100,vk,Lp(vk)|(again?1L<<30:0));}
public static void Up(IntPtr h,int vk){Post(h,0x101,vk,Lp(vk)|0xC0000000L);}
public static void Key(IntPtr h,int vk){Down(h,vk,false);Up(h,vk);}
public static RECT ItemRect(IntPtr list,int row,int part){IntPtr n;var b=new byte[16];BitConverter.GetBytes(part).CopyTo(b,0);WriteProcessMemory(hp,mem,b,(IntPtr)16,out n);Send(list,0x100E,row,(long)mem);ReadProcessMemory(hp,mem,b,(IntPtr)16,out n);return new RECT{L=BitConverter.ToInt32(b,0),T=BitConverter.ToInt32(b,4),R=BitConverter.ToInt32(b,8),B=BitConverter.ToInt32(b,12)};}
public static string ItemText(IntPtr list,int row,int sub){IntPtr n;var b=new byte[88];BitConverter.GetBytes(sub).CopyTo(b,8);BitConverter.GetBytes((long)mem+256).CopyTo(b,24);BitConverter.GetBytes(1000).CopyTo(b,32);WriteProcessMemory(hp,mem,b,(IntPtr)88,out n);Send(list,0x1073,row,(long)mem);var t=new byte[2000];ReadProcessMemory(hp,(IntPtr)((long)mem+256),t,(IntPtr)2000,out n);var s=Encoding.Unicode.GetString(t);int z=s.IndexOf('\0');return z<0?s:s.Substring(0,z);}
// every item of the tree in sight: text and rectangle
public class TI{public long H;public string Name;public int X,Y;public int Depth;}
public static List<TI> TreeItems(IntPtr tree){var o=new List<TI>();IntPtr n;long it=Send(tree,0x110A,0,0);int guard=0;var st=new Stack<KeyValuePair<long,int>>();if(it!=0&&it!=long.MinValue)st.Push(new KeyValuePair<long,int>(it,0));
 while(st.Count>0&&guard++<400){var kv=st.Pop();it=kv.Key;long nx=Send(tree,0x110A,1,it);if(nx!=0&&nx!=long.MinValue)st.Push(new KeyValuePair<long,int>(nx,kv.Value));
  var b=new byte[56];BitConverter.GetBytes(1).CopyTo(b,0);BitConverter.GetBytes(it).CopyTo(b,8);BitConverter.GetBytes((long)mem+256).CopyTo(b,24);BitConverter.GetBytes(500).CopyTo(b,32);WriteProcessMemory(hp,mem,b,(IntPtr)56,out n);if(Send(tree,0x113E,0,(long)mem)==1){var t=new byte[1000];ReadProcessMemory(hp,(IntPtr)((long)mem+256),t,(IntPtr)1000,out n);var s=Encoding.Unicode.GetString(t);int z=s.IndexOf('\0');s=z<0?s:s.Substring(0,z);
  var r=new byte[16];BitConverter.GetBytes(it).CopyTo(r,0);WriteProcessMemory(hp,mem,r,(IntPtr)16,out n);if(Send(tree,0x1104,1,(long)mem)==1){ReadProcessMemory(hp,mem,r,(IntPtr)16,out n);o.Add(new TI{H=it,Name=s,X=BitConverter.ToInt32(r,0)+4,Y=(BitConverter.ToInt32(r,4)+BitConverter.ToInt32(r,12))/2,Depth=kv.Value});}}
  long ch=Send(tree,0x110A,4,it);if(ch!=0&&ch!=long.MinValue)st.Push(new KeyValuePair<long,int>(ch,kv.Value+1));}
 return o;}
// Every row the tree has, also the folded ones, from the top: name, depth, whether it's open, and the number that Blaze keeps with it.
public class TR{public long H;public string Name;public int Depth;public bool Open;public bool Kids;public long Place;public int X,Y;}
static TR Row(IntPtr tree,long it){IntPtr n;var b=new byte[56];BitConverter.GetBytes(0x4D).CopyTo(b,0);BitConverter.GetBytes(it).CopyTo(b,8);BitConverter.GetBytes(0x20).CopyTo(b,20);BitConverter.GetBytes((long)mem+256).CopyTo(b,24);BitConverter.GetBytes(300).CopyTo(b,32);WriteProcessMemory(hp,mem,b,(IntPtr)56,out n);if(Send(tree,0x113E,0,(long)mem)!=1)return null;var t=new byte[856];ReadProcessMemory(hp,mem,t,(IntPtr)856,out n);var s=Encoding.Unicode.GetString(t,256,600);int z=s.IndexOf('\0');return new TR{H=it,Name=z<0?s:s.Substring(0,z),Open=(BitConverter.ToInt32(t,16)&0x20)!=0,Kids=BitConverter.ToInt32(t,44)!=0,Place=BitConverter.ToInt64(t,48)};}
public static List<TR> Walk(IntPtr tree,int most){var o=new List<TR>();var st=new Stack<KeyValuePair<long,int>>();long it=Send(tree,0x110A,0,0);if(it!=0&&it!=long.MinValue)st.Push(new KeyValuePair<long,int>(it,0));
 while(st.Count>0&&o.Count<most){var kv=st.Pop();var r=Row(tree,kv.Key);if(r==null)continue;r.Depth=kv.Value;o.Add(r);long nx=Send(tree,0x110A,1,kv.Key);if(nx!=0&&nx!=long.MinValue)st.Push(new KeyValuePair<long,int>(nx,kv.Value));long ch=Send(tree,0x110A,4,kv.Key);if(ch!=0&&ch!=long.MinValue)st.Push(new KeyValuePair<long,int>(ch,kv.Value+1));}return o;}
public static TR Find(IntPtr tree,string name){foreach(var r in Walk(tree,30000))if(r.Name==name)return r;return null;}
[DllImport("user32.dll",EntryPoint="GetDC")]static extern IntPtr DcOf(IntPtr h);[DllImport("user32.dll",EntryPoint="ReleaseDC")]static extern int DcBack(IntPtr h,IntPtr dc);[DllImport("gdi32.dll")]static extern uint GetPixel(IntPtr dc,int x,int y);
// The colours down one column of a window as they are on it now. PrintWindow could have it drawn anew, which would hide a row that wasn't.
public static uint[] Column(IntPtr h,int x,int[] ys){var dc=DcOf(h);var o=new uint[ys.Length];for(int i=0;i<ys.Length;i++)o[i]=GetPixel(dc,x,ys[i]);DcBack(h,dc);return o;}
// The rows in sight, with a point on each name.
public static List<TR> InSight(IntPtr tree){var o=new List<TR>();RECT c;GetClientRect(tree,out c);IntPtr n;long it=Send(tree,0x110A,5,0);while(it!=0&&it!=long.MinValue&&o.Count<200){var r=new byte[16];BitConverter.GetBytes(it).CopyTo(r,0);WriteProcessMemory(hp,mem,r,(IntPtr)16,out n);if(Send(tree,0x1104,1,(long)mem)!=1)break;ReadProcessMemory(hp,mem,r,(IntPtr)16,out n);int t=BitConverter.ToInt32(r,4),b=BitConverter.ToInt32(r,12);if(b>c.B)break;var w=Row(tree,it);if(w!=null){w.X=BitConverter.ToInt32(r,0);w.Y=(t+b)/2;o.Add(w);}it=Send(tree,0x110A,6,it);}return o;}
// What of a row is at this point: 2 the icon, 4 the name, 16 the arrow.
public static int HitAt(IntPtr tree,int x,int y){IntPtr n;var b=new byte[24];BitConverter.GetBytes(x).CopyTo(b,0);BitConverter.GetBytes(y).CopyTo(b,4);WriteProcessMemory(hp,mem,b,(IntPtr)24,out n);Send(tree,0x1111,0,(long)mem);ReadProcessMemory(hp,mem,b,(IntPtr)24,out n);return BitConverter.ToInt32(b,8);}
[DllImport("shlwapi.dll",CharSet=CharSet.Unicode)]public static extern int StrCmpLogicalW(string a,string b);
public static List<string> Menu(IntPtr popup){var o=new List<string>();long m=Send(popup,0x1E1,0,0);if(m==0||m==long.MinValue)return o;int c=GetMenuItemCount((IntPtr)m);for(uint i=0;i<c;i++){var s=new StringBuilder(300);GetMenuStringW((IntPtr)m,i,s,300,0x400);o.Add(s.ToString());}return o;}
// What a tooltip of the pane says for one of its buttons, without showing it.
public static string Tip(IntPtr tip,IntPtr pane,IntPtr of){IntPtr n;var b=new byte[72];BitConverter.GetBytes(72).CopyTo(b,0);BitConverter.GetBytes(1).CopyTo(b,4);BitConverter.GetBytes((long)pane).CopyTo(b,8);BitConverter.GetBytes((long)of).CopyTo(b,16);BitConverter.GetBytes((long)mem+256).CopyTo(b,48);WriteProcessMemory(hp,mem,b,(IntPtr)72,out n);WriteProcessMemory(hp,(IntPtr)((long)mem+256),new byte[2],(IntPtr)2,out n);Send(tip,0x438,500,(long)mem);var t=new byte[1000];ReadProcessMemory(hp,(IntPtr)((long)mem+256),t,(IntPtr)1000,out n);var s=Encoding.Unicode.GetString(t);int z=s.IndexOf('\0');return z<0?s:s.Substring(0,z);}
// All top windows of that class, also those that aren't shown.
public static List<IntPtr> AllTops(uint pid,string cls){var l=new List<IntPtr>();EnumWindows((h,x)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&Cls(h)==cls)l.Add(h);return true;},IntPtr.Zero);return l;}
// A menu's items as they are, with the ampersands, and "[grey] " before those that can't be chosen. "" for a line.
[DllImport("user32.dll")]static extern uint GetMenuState(IntPtr m,uint i,uint f);
public static List<string> Items(IntPtr m){var o=new List<string>();int c=GetMenuItemCount(m);for(uint i=0;i<c;i++){var s=new StringBuilder(300);GetMenuStringW(m,i,s,300,0x400);uint f=GetMenuState(m,i,0x400);o.Add(s.Length==0?"":((f&3)!=0?"[grey] ":"")+s);}return o;}
public static List<string> PopupItems(IntPtr popup){return Items((IntPtr)Send(popup,0x1E1,0,0));}
public static List<string> BarItems(IntPtr main,string menu){var m=GetMenu(main);int c=GetMenuItemCount(m);for(uint i=0;i<c;i++){var s=new StringBuilder(300);GetMenuStringW(m,i,s,300,0x400);if(s.ToString().Replace("&","")==menu)return Items(GetSubMenu(m,(int)i));}return new List<string>();}
public static void Dpi(IntPtr main,int dpi){IntPtr n;RECT r;GetWindowRect(main,out r);var b=new byte[16];BitConverter.GetBytes(r.L).CopyTo(b,0);BitConverter.GetBytes(r.T).CopyTo(b,4);BitConverter.GetBytes(r.R).CopyTo(b,8);BitConverter.GetBytes(r.B).CopyTo(b,12);IntPtr at=(IntPtr)((long)mem+4096);WriteProcessMemory(hp,at,b,(IntPtr)16,out n);Send(main,0x2E0,(dpi<<16)|dpi,(long)at);}
[DllImport("user32.dll")]static extern bool AttachThreadInput(uint a,uint b,bool on);[DllImport("kernel32.dll")]static extern uint GetCurrentThreadId();[DllImport("user32.dll")]static extern bool SetKeyboardState(byte[] s);[DllImport("user32.dll")]static extern bool GetKeyboardState(byte[] s);
// a key with Ctrl held, as the target thread alone sees it
public static bool CtrlKey(IntPtr main,IntPtr to,int vk){uint p;uint t=GetWindowThreadProcessId(main,out p);uint me=GetCurrentThreadId();if(!AttachThreadInput(me,t,true))return false;var old=new byte[256];GetKeyboardState(old);var s=(byte[])old.Clone();s[0x11]=0x80;s[0xA2]=0x80;SetKeyboardState(s);Post(to,0x100,0x11,1);Post(to,0x100,vk,1);Alive(main,3000);Post(to,0x101,vk,0xC0000001L);Post(to,0x101,0x11,0xC0000001L);Alive(main,3000);s[0x11]=0;s[0xA2]=0;SetKeyboardState(s);AttachThreadInput(me,t,false);return true;}
[DllImport("user32.dll")]static extern IntPtr GetMenu(IntPtr h);[DllImport("user32.dll")]static extern IntPtr GetSubMenu(IntPtr m,int i);[DllImport("user32.dll")]static extern uint GetMenuItemID(IntPtr m,int i);
public static void MenuIds(IntPtr m,string path,Dictionary<string,uint> o){int c=GetMenuItemCount(m);for(int i=0;i<c;i++){var s=new StringBuilder(300);GetMenuStringW(m,(uint)i,s,300,0x400);var n=path+s.ToString().Split((char)9)[0].Replace("&","");var u=GetSubMenu(m,i);if(u!=IntPtr.Zero)MenuIds(u,n+">",o);else if(s.Length>0)o[n]=GetMenuItemID(m,i);}}
public static Dictionary<string,uint> Bar(IntPtr main){var o=new Dictionary<string,uint>();MenuIds(GetMenu(main),"",o);return o;}
// One key with Ctrl (C), Shift (S) or Alt (A) held, for the test window's thread alone. The held keys stay down until the window has had time to handle it: a sent
// message overtakes posted ones, so waiting for an answer to one isn't enough.
public static bool Chord(IntPtr main,IntPtr to,string with,int vk){uint p;uint t=GetWindowThreadProcessId(main,out p);uint me=GetCurrentThreadId();if(!AttachThreadInput(me,t,true))return false;
 try{var old=new byte[256];GetKeyboardState(old);var s=(byte[])old.Clone();bool alt=with.Contains("A")&&!with.Contains("C");uint dn=alt?0x104u:0x100u,up=alt?0x105u:0x101u;long bit=alt?1L<<29:0;
 var held=new List<int>();if(with.Contains("C")){held.Add(0x11);s[0xA2]=0x80;}if(with.Contains("S")){held.Add(0x10);s[0xA0]=0x80;}if(with.Contains("A")){held.Add(0x12);s[0xA4]=0x80;}
 foreach(int k in held)s[k]=0x80;SetKeyboardState(s);foreach(int k in held)Post(to,dn,k,Lp(k)|bit);Post(to,dn,vk,Lp(vk)|bit);System.Threading.Thread.Sleep(90);
 Post(to,up,vk,Lp(vk)|bit|0xC0000000L);System.Threading.Thread.Sleep(40);foreach(int k in held)Post(to,up,k,Lp(k)|0xC0000000L);System.Threading.Thread.Sleep(40);
 foreach(int k in held)s[k]=0;s[0xA2]=0;s[0xA0]=0;s[0xA4]=0;SetKeyboardState(s);return true;}finally{AttachThreadInput(me,t,false);}}
// Real input, for the few tests that need it (a drag from Explorer, coming to the front). It goes to whatever is in front, so look there first.
[DllImport("user32.dll")]static extern uint SendInput(uint n,byte[] b,int size);[DllImport("user32.dll")]static extern int GetSystemMetrics(int i);
[DllImport("user32.dll")]static extern IntPtr WindowFromPoint(long p);[DllImport("user32.dll")]static extern IntPtr GetAncestor(IntPtr h,uint f);[DllImport("user32.dll")]public static extern bool ShowWindow(IntPtr h,int c);
[DllImport("user32.dll")]public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);[DllImport("user32.dll",EntryPoint="SystemParametersInfoW")]static extern bool Spi(uint a,uint b,ref uint c,uint d);
// How long after the last input Windows keeps other programs from coming forward, in ms. 0: it never does.
public static uint LockTime(){uint v=0;Spi(0x2000,0,ref v,0);return v;}
static readonly List<int> held=new List<int>();static bool button;
static void MouseIn(int x,int y,uint f){var b=new byte[40];BitConverter.GetBytes(x).CopyTo(b,8);BitConverter.GetBytes(y).CopyTo(b,12);BitConverter.GetBytes(f).CopyTo(b,20);SendInput(1,b,40);}
public static void RealMove(int x,int y){int l=GetSystemMetrics(76),t=GetSystemMetrics(77),w=GetSystemMetrics(78),h=GetSystemMetrics(79);MouseIn((int)Math.Round((x-l)*65535.0/(w-1)),(int)Math.Round((y-t)*65535.0/(h-1)),0xC001);}
public static void RealButton(bool down){button=down;MouseIn(0,0,down?2u:4u);}
public static void RealRight(bool down){MouseIn(0,0,down?8u:16u);}
// The side buttons: 1 is Back, 2 is Forward.
public static void RealWheel(int by){var b=new byte[40];BitConverter.GetBytes(by).CopyTo(b,16);BitConverter.GetBytes(0x800u).CopyTo(b,20);SendInput(1,b,40);}
public static void RealSide(int which,bool down){var b=new byte[40];BitConverter.GetBytes(which).CopyTo(b,16);BitConverter.GetBytes(down?0x80u:0x100u).CopyTo(b,20);SendInput(1,b,40);}
public static void RealKey(int vk,bool down){held.Remove(vk);if(down)held.Add(vk);var b=new byte[40];BitConverter.GetBytes(1).CopyTo(b,0);BitConverter.GetBytes((ushort)vk).CopyTo(b,8);BitConverter.GetBytes((ushort)MapVirtualKeyW((uint)vk,0)).CopyTo(b,10);BitConverter.GetBytes((down?0u:2u)|((vk>=0x21&&vk<=0x28)||vk==0x2D||vk==0x2E||vk==0x5B?1u:0u)).CopyTo(b,12);SendInput(1,b,40);}
// One drag from here to there in one go. Explorer answers no other program while it drags, so nothing may be asked of it then, not even by releasing an object
// of its, which PowerShell does whenever it likes. "" if the button went up over the window it was meant for. The button never stays down: a thread sees to that.
public static string RealDrag(int x0,int y0,int x1,int y1,IntPtr onto,bool stop){return RealDrag(x0,y0,x1,y1,onto,stop,0);}
// hold: a key that goes down once the drag has begun, and up after the drop, such as Shift for moving.
public static string RealDrag(int x0,int y0,int x1,int y1,IntPtr onto,bool stop,int hold){var s=RealHold(x0,y0,x1,y1,onto,stop,hold);if(s=="")RealDrop(hold);return s;}
// The two halves of it: until the button is over its place, and letting go of it there. In between there are a few seconds to look at the screen; LetGo calls it off.
public static string RealHold(int x0,int y0,int x1,int y1,IntPtr onto,bool stop,int hold){
 RealMove(x0,y0);System.Threading.Thread.Sleep(150);uint mark=LastInput();RealButton(true);System.Threading.Thread.Sleep(150);mark=LastInput();
 var net=new System.Threading.Thread(()=>{for(int i=0;i<60&&button;i++)System.Threading.Thread.Sleep(100);if(button)LetGo();});net.IsBackground=true;net.Start();
 for(int s=1;s<=20;s++){if(stop&&LastInput()!=mark){LetGo();return "somebody";}if(hold!=0&&s==6)RealKey(hold,true);RealMove(x0+(x1-x0)*s/20,y0+(y1-y0)*s/20);System.Threading.Thread.Sleep(25);mark=LastInput();}
 System.Threading.Thread.Sleep(250);if(stop&&LastInput()!=mark){LetGo();return "somebody";}var over=At(x1,y1);if(over!=onto){uint op;GetWindowThreadProcessId(over,out op);var or=new RECT();GetWindowRect(over,out or);LetGo();return "covered by a window of class "+Cls(over)+", process "+op+", at "+or.L+","+or.T+" to "+or.R+","+or.B;}return "";}
public static void RealDrop(int hold){RealButton(false);if(hold!=0){System.Threading.Thread.Sleep(150);RealKey(hold,false);}}
// Whatever is still held. A drag is called off with Esc before the button goes up, so that nothing is dropped anywhere.
// However a run goes wrong, it ends (a later call takes the place of the one before): the button and the keys are let go, and the tested Blaze goes with it.
static int turn;public static void Limit(int ms,int blaze){int mine=++turn;var t=new System.Threading.Thread(()=>{System.Threading.Thread.Sleep(ms);if(mine!=turn)return;try{LetGo();}catch{}RealButton(false);try{System.Diagnostics.Process.GetProcessById(blaze).Kill();}catch{}Environment.Exit(3);});t.IsBackground=true;t.Start();}
public static void LetGo(){if(button){RealKey(0x1B,true);RealKey(0x1B,false);System.Threading.Thread.Sleep(120);RealButton(false);}foreach(int k in held.ToArray())RealKey(k,false);}
// The top window at a point of the screen.
public static IntPtr At(int x,int y){return GetAncestor(WindowFromPoint(((long)y<<32)|(uint)x),2);}
// Is a menu open, or the menu bar waiting for a letter?
public static bool InMenu(IntPtr main){uint p;uint t=GetWindowThreadProcessId(main,out p);var g=new GTI();g.cb=Marshal.SizeOf(typeof(GTI));GetGUIThreadInfo(t,ref g);return (g.flags&4)!=0;}
public static IntPtr Focus(IntPtr main){uint p;uint t=GetWindowThreadProcessId(main,out p);var g=new GTI();g.cb=Marshal.SizeOf(typeof(GTI));GetGUIThreadInfo(t,ref g);return g.focus;}
}
