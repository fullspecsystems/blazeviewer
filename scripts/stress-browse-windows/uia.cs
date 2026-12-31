// Windows' own UI Automation (the COM one that Narrator uses), just enough of it to read buttons and press them. The one in .NET brings descriptions of its own.
using System;using System.Collections.Generic;using System.Runtime.InteropServices;
[ComImport,Guid("352ffba8-0973-437c-a61f-f64cafd81df9"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface ICond{}
[ComImport,Guid("14314595-b4bc-4055-95f2-58f2e42c9855"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface IElems{int Length();IElem Get(int i);}
[ComImport,Guid("fb377fbe-8ea6-46d5-9c73-6499642d3059"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface IInvoke{void Invoke();}
[ComImport,Guid("94cf8058-9b8d-4ab9-8bfd-4cd0a33c8c70"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface IToggle{void Toggle();}
[ComImport,Guid("d22108aa-8ac5-49a5-837b-37bbb3d7591e"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface IElem{
 void SetFocus();void GetRuntimeId(out IntPtr id);IElem FindFirst(int scope,ICond c);IElems FindAll(int scope,ICond c);
 void r1();void r2();void r3();[return:MarshalAs(UnmanagedType.Struct)]object Prop(int id);
 void r4();void r5();void r6();void r7();void r8();[return:MarshalAs(UnmanagedType.IUnknown)]object Pattern(int id);}
[ComImport,Guid("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface IAuto{
 void a1();void a2();void a3();IElem FromHandle(IntPtr h);void a5();IElem Focused();void a7();void a8();void a9();void a10();void a11();
 void w1();void w2();void w3();ICond Raw();ICond Control();ICond Content();}
public class Seen{public IElem E;public string Name,Kind;public int Type;public bool Enabled,Focusable,Off;public bool CanInvoke,CanToggle;public int State;public double[] At;}
public static class Uia{
 static readonly IAuto a=(IAuto)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("ff48dba4-60ef-4201-aa87-54103eef594e")));
 static bool Yes(object o){return o is bool&&(bool)o;}
 public static Seen Look(IElem e){var s=new Seen{E=e,Name=e.Prop(30005) as string,Kind=e.Prop(30004) as string,Type=(int)e.Prop(30003),Enabled=Yes(e.Prop(30010)),Focusable=Yes(e.Prop(30009)),Off=Yes(e.Prop(30022)),CanInvoke=Yes(e.Prop(30031)),CanToggle=Yes(e.Prop(30041)),At=e.Prop(30001) as double[]};s.State=s.CanToggle?(int)e.Prop(30086):-1;return s;}
 // Everything below a window that Narrator would stop at.
 public static List<Seen> Below(IntPtr h){var l=new List<Seen>();var all=a.FromHandle(h).FindAll(4,a.Control());for(int i=0;i<all.Length();i++)l.Add(Look(all.Get(i)));return l;}
 public static Seen Focused(){return Look(a.Focused());}
 public static void Focus(Seen s){s.E.SetFocus();}
 public static void Press(Seen s){if(s.CanToggle)((IToggle)s.E.Pattern(10015)).Toggle();else ((IInvoke)s.E.Pattern(10000)).Invoke();}
}
