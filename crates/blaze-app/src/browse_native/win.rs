//! Messages, styles and flags of the common controls, as numbers: the crate's typed wrappers differ from one constant to
//! the next, and these are passed through `SendMessageW` as plain integers anyway.

pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_APPCOMMAND: u32 = 0x0319;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_SETREDRAW: u32 = 0x000B;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_DRAWITEM: u32 = 0x002B;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_NOTIFY: u32 = 0x004E;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
/// The colour a button is erased with before it's drawn.
pub const WM_CTLCOLORBTN: u32 = 0x0135;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_APP_BOUNCE: u32 = 0x8000 + 0x260;
/// A name's field has opened: its own window procedure goes on it now (wParam: the field), after the list's or tree's.
pub const WM_APP_FIELD_HOOK: u32 = 0x8000 + 0x261;
/// A drive's or computer's paths of a plain list came, marked; `lParam` is their box (`drop::arrived`).
pub const WM_APP_LATE: u32 = 0x8000 + 0x262;

pub const MK_SHIFT: usize = 0x0004;
pub const MK_CONTROL: usize = 0x0008;
pub const WM_MOUSEWHEEL: u32 = 0x020A;

pub const VK_TAB: usize = 0x09;
pub const VK_RETURN: usize = 0x0D;
pub const VK_ESCAPE: usize = 0x1B;
pub const VK_DOWN: usize = 0x28;

pub const BN_CLICKED: u32 = 0;
pub const BN_DOUBLECLICKED: u32 = 5;
pub const EN_CHANGE: u32 = 0x0300;
pub const BS_OWNERDRAW: u32 = 0x000B;
pub const ES_AUTOHSCROLL: u32 = 0x0080;
pub const EM_SETSEL: u32 = 0x00B1;
/// Where an edit's selection begins and ends, in the low and high words.
pub const EM_GETSEL: u32 = 0x00B0;
/// The selection in an edit replaced, as typing replaces it.
pub const EM_REPLACESEL: u32 = 0x00C2;
pub const EM_SETCUEBANNER: u32 = 0x1501;
pub const ODS_SELECTED: u32 = 0x0001;
pub const ODS_DISABLED: u32 = 0x0004;

// The list.
pub const LVS_REPORT: u32 = 0x0001;
pub const LVS_SHOWSELALWAYS: u32 = 0x0008;
pub const LVS_SHAREIMAGELISTS: u32 = 0x0040;
pub const LVS_OWNERDATA: u32 = 0x1000;
pub const LVS_EX_FULLROWSELECT: usize = 0x0020;
pub const LVS_EX_DOUBLEBUFFER: usize = 0x0001_0000;
pub const LVM_SETBKCOLOR: u32 = 0x1001;
pub const LVM_SETIMAGELIST: u32 = 0x1003;
pub const LVM_GETITEMCOUNT: u32 = 0x1004;
pub const LVM_GETITEMRECT: u32 = 0x100E;
pub const LVM_GETSUBITEMRECT: u32 = 0x1038;
pub const LVM_HITTEST: u32 = 0x1012;
pub const LVM_GETITEMSTATE: u32 = 0x102C;
pub const LVM_GETSTRINGWIDTHW: u32 = 0x1057;
pub const LVM_ENSUREVISIBLE: u32 = 0x1013;
pub const LVM_REDRAWITEMS: u32 = 0x1015;
pub const LVM_DELETECOLUMN: u32 = 0x101C;
pub const LVM_SETCOLUMNWIDTH: u32 = 0x101E;
pub const LVM_GETHEADER: u32 = 0x101F;
pub const LVM_SETTEXTCOLOR: u32 = 0x1024;
pub const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
pub const LVM_GETTOPINDEX: u32 = 0x1027;
/// Scrolls the rows by so many pixels (lParam), from where they are.
pub const LVM_SCROLL: u32 = 0x1014;
pub const LVM_GETCOUNTPERPAGE: u32 = 0x1028;
pub const LVM_GETORIGIN: u32 = 0x1029;
pub const LVM_SETITEMSTATE: u32 = 0x102B;
pub const LVM_SETITEMCOUNT: u32 = 0x102F;
pub const LVM_SETICONSPACING: u32 = 0x1035;
pub const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
pub const LVM_INSERTCOLUMNW: u32 = 0x1061;
pub const LVM_SETVIEW: u32 = 0x108E;
pub const LV_VIEW_ICON: usize = 0;
pub const LV_VIEW_DETAILS: usize = 1;
pub const LVSICF_NOSCROLL: isize = 0x0002;
pub const LVSIL_NORMAL: usize = 0;
pub const LVSIL_SMALL: usize = 1;
pub const LVIR_BOUNDS: i32 = 0;
pub const LVIR_ICON: i32 = 1;
pub const LVIR_LABEL: i32 = 2;
/// The icon and the name, without the other columns.
pub const LVIR_SELECTBOUNDS: i32 = 3;
pub const LVIS_FOCUSED: u32 = 0x0001;
pub const LVIS_SELECTED: u32 = 0x0002;
pub const LVIF_TEXT: u32 = 0x0001;
pub const LVIF_IMAGE: u32 = 0x0002;
pub const LVIF_STATE: u32 = 0x0008;
pub const LVCF_FMT: u32 = 0x0001;
pub const LVCF_WIDTH: u32 = 0x0002;
pub const LVCF_TEXT: u32 = 0x0004;
pub const LVCFMT_RIGHT: i32 = 0x0001;
pub const HDM_GETITEMW: u32 = 0x120B;
pub const HDM_SETITEMW: u32 = 0x120C;
pub const HDI_FORMAT: u32 = 0x0004;
pub const HDF_SORTDOWN: i32 = 0x0200;
pub const HDF_SORTUP: i32 = 0x0400;

// Notifications.
pub const NM_RCLICK: u32 = (-5i32) as u32;
pub const NM_CUSTOMDRAW: u32 = (-12i32) as u32;
pub const LVN_COLUMNCLICK: u32 = (-108i32) as u32;
pub const LVN_GETDISPINFOW: u32 = (-177i32) as u32;
pub const LVN_GETEMPTYMARKUP: u32 = (-187i32) as u32;
pub const LVN_BEGINLABELEDITW: u32 = (-175i32) as u32;
pub const LVN_ENDLABELEDITW: u32 = (-176i32) as u32;
pub const TVN_BEGINLABELEDITW: u32 = (-459i32) as u32;
pub const TVN_ENDLABELEDITW: u32 = (-460i32) as u32;
pub const LVS_EDITLABELS: u32 = 0x0200;
pub const TVS_EDITLABELS: u32 = 0x0008;
pub const LVM_EDITLABELW: u32 = 0x1076;
pub const LVM_GETEDITCONTROL: u32 = 0x1018;
pub const TVM_EDITLABELW: u32 = 0x1141;
pub const TVM_GETEDITCONTROL: u32 = 0x110F;
pub const EM_SHOWBALLOONTIP: u32 = 0x1503;
pub const EM_HIDEBALLOONTIP: u32 = 0x1504;
pub const CDDS_PREPAINT: u32 = 0x0001;
pub const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
pub const CDDS_ITEMPOSTPAINT: u32 = 0x0001_0002;
pub const CDDS_POSTPAINT: u32 = 0x0002;
pub const CDRF_DODEFAULT: isize = 0;
pub const CDRF_NOTIFYPOSTPAINT: isize = 0x10;
pub const CDRF_NOTIFYITEMDRAW: isize = 0x20;

// The tree.
pub const TVS_HASBUTTONS: u32 = 0x0001;
pub const TVS_LINESATROOT: u32 = 0x0004;
pub const TVS_SHOWSELALWAYS: u32 = 0x0020;
pub const TVS_TRACKSELECT: u32 = 0x0200;
pub const TVS_FULLROWSELECT: u32 = 0x1000;
pub const TVS_NOHSCROLL: u32 = 0x8000;
pub const TVS_EX_DOUBLEBUFFER: usize = 0x0004;
pub const TVM_DELETEITEM: u32 = 0x1101;
pub const TVM_EXPAND: u32 = 0x1102;
pub const TVM_SETIMAGELIST: u32 = 0x1109;
pub const TVM_GETNEXTITEM: u32 = 0x110A;
pub const TVM_SELECTITEM: u32 = 0x110B;
pub const TVM_HITTEST: u32 = 0x1111;
pub const TVM_ENSUREVISIBLE: u32 = 0x1114;
pub const TVM_GETITEMRECT: u32 = 0x1104;
pub const TVM_SETITEMHEIGHT: u32 = 0x111B;
pub const TVM_SETBKCOLOR: u32 = 0x111D;
pub const TVM_SETTEXTCOLOR: u32 = 0x111E;
pub const TVM_SETEXTENDEDSTYLE: u32 = 0x112C;
pub const TVM_INSERTITEMW: u32 = 0x1132;
pub const TVM_GETITEMW: u32 = 0x113E;
/// A tree item's parts changed (its place in `Shared::tree_nodes`, after rows before it came or went).
pub const TVM_SETITEMW: u32 = 0x113F;
pub const TVSIL_NORMAL: usize = 0;
pub const TVM_GETIMAGELIST: u32 = 0x1108;
/// Ends the list's label edit without a name (as Esc does).
pub const LVM_CANCELEDITLABEL: u32 = 0x1000 + 179;
/// Ends the tree's label edit; with `wParam` true, without a name.
pub const TVM_ENDEDITLABELNOW: u32 = 0x1116;
pub const TVE_EXPAND: usize = 0x0002;
/// Folds an open item, or opens a folded one.
pub const TVE_TOGGLE: usize = 0x0003;
pub const TVGN_FIRSTVISIBLE: usize = 0x0005;
pub const TVGN_CARET: usize = 0x0009;
pub const TVI_ROOT: isize = -0x10000;
/// A tree item goes first among its siblings.
pub const TVI_FIRST: isize = -0xFFFF;
pub const TVIF_TEXT: u32 = 0x0001;
pub const TVIF_IMAGE: u32 = 0x0002;
pub const TVIF_PARAM: u32 = 0x0004;
/// A tree item's state (open, selected) in `TVITEMW::state`.
pub const TVIF_STATE: u32 = 0x0008;
pub const TVIF_SELECTEDIMAGE: u32 = 0x0020;
pub const TVIF_CHILDREN: u32 = 0x0040;
pub const TVHT_ONITEM: u32 = 0x0046;
pub const TVHT_ONITEMBUTTON: u32 = 0x0010;
pub const TVHT_ONITEMRIGHT: u32 = 0x0020;
pub const TVHT_ONITEMINDENT: u32 = 0x0008;

// Menus.
pub const MF_STRING: u32 = 0x0000;
pub const MF_GRAYED: u32 = 0x0001;
pub const MF_CHECKED: u32 = 0x0008;
pub const MF_SEPARATOR: u32 = 0x0800;
pub const TPM_RETURNCMD: u32 = 0x0100;
pub const TPM_RIGHTBUTTON: u32 = 0x0002;
