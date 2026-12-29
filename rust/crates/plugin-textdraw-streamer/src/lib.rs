//! Plugin textdraw-streamer ditulis ulang Rust (plugin ke-51),
//! API persis `pawn/textdraw-streamer.inc` upstream
//! nexquery/samp-textdraw-streamer v2.0.4 (94 native Dynamic* +
//! 3 forward) DITAMBAH API lama v1.6.2 (44 native PText*/YSF +
//! 3 forward) yang dipakai gamemode lama lewat hook ALS
//! `CreatePlayerTextDraw` -> `CreatePTextdraw` dkk.
//!
//! Model upstream: textdraw dynamic disimpan plugin tanpa batas
//! jumlah (id mulai 1, slot bebas dipakai ulang terkecil);
//! materialisasi ke textdraw asli server (pool global 2048,
//! per-pemain 256) hanya saat Show, dan textdraw asli dihancurkan
//! lagi saat Hide terakhir sehingga slot asli bebas. Setter
//! mengubah data tersimpan dan, bila sedang termaterialisasi,
//! meneruskan ke native core. SetPos menghancurkan + materialisasi
//! ulang. Disconnect membersihkan pool per-pemain dan visibilitas
//! global (event ABI minor 2 `on_player_event`); klik textdraw
//! diteruskan ke forward dynamic (id dynamic, bukan id asli).
//!
//! Batas jujur:
//! - `DynamicTextDrawShowForAll` di sini menambahkan semua pemain
//!   terhubung ke daftar visible (upstream punya bug: bila sudah
//!   visible untuk seseorang, daftar tidak ditambah).
//! - Format variadic Create/SetString mendukung %d %i %f %x %X
//!   %b %c %s %% dengan lebar/presisi dasar; %s membaca snapshot
//!   variadic host.
//! - Visual pemain nyata belum teruji (tanpa client asli).

use samp_plugin_sdk::{ForwardTarget, Host, NativeCall, Plugin, Value};
#[cfg(feature = "export")]
use samp_plugin_sdk::export_plugin;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub const INVALID_ID: i32 = -1;
const MAX_PLAYERS: i32 = 1000;

#[derive(Debug, Clone)]
pub struct Td {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub letter_x: f32,
    pub letter_y: f32,
    pub text_x: f32,
    pub text_y: f32,
    pub alignment: i32,
    pub color: i32,
    pub use_box: i32,
    pub box_color: i32,
    pub shadow: i32,
    pub outline: i32,
    pub bg_color: i32,
    pub font: i32,
    pub proportional: i32,
    pub selectable: i32,
    pub model: i32,
    pub rot: [f32; 3],
    pub zoom: f32,
    pub veh_col: [i32; 2],
    pub extra: HashMap<i32, i32>,
    pub float_data: f32,
    pub array_data: Vec<i32>,
    pub real_id: Option<i32>,
    /// Global saja: pemain yang sedang melihat.
    pub visible: HashSet<i32>,
}

impl Td {
    fn new(x: f32, y: f32, text: String) -> Self {
        Td {
            x,
            y,
            text,
            letter_x: 0.0,
            letter_y: 0.0,
            text_x: 0.0,
            text_y: 0.0,
            alignment: 1,
            color: -2,
            use_box: 0,
            box_color: -2,
            shadow: 2,
            outline: 0,
            bg_color: -2,
            font: 1,
            proportional: 1,
            selectable: 0,
            model: 0,
            rot: [0.0; 3],
            zoom: 1.0,
            veh_col: [-2, -2],
            extra: HashMap::new(),
            float_data: 0.0,
            array_data: Vec::new(),
            real_id: None,
            visible: HashSet::new(),
        }
    }
}

#[derive(Default)]
pub struct Pool {
    map: HashMap<i32, Td>,
    free: BTreeSet<i32>,
    next: i32,
    total_created: i32,
}

impl Pool {
    fn alloc(&mut self, td: Td) -> i32 {
        let id = if let Some(id) = self.free.iter().next().copied() {
            self.free.remove(&id);
            id
        } else {
            self.next += 1;
            self.next
        };
        self.total_created += 1;
        self.map.insert(id, td);
        id
    }
    fn remove(&mut self, id: i32) -> Option<Td> {
        let td = self.map.remove(&id)?;
        self.free.insert(id);
        Some(td)
    }
}

#[derive(Default)]
pub struct Engine {
    pub global: Pool,
    pub player: HashMap<i32, Pool>,
    pub connected: HashSet<i32>,
}

/// Jembatan native core; `Host` asli atau mock test.
pub trait Bridge {
    fn core(&self, name: &str, sig: &str, args: &[Value]) -> Option<i32>;
}

impl Bridge for Host {
    fn core(&self, name: &str, sig: &str, args: &[Value]) -> Option<i32> {
        self.call_core_native(name, sig, args)
    }
}

fn c(v: i32) -> Value {
    Value::Cell(v)
}
fn f(v: f32) -> Value {
    Value::Float(v)
}
fn s(v: &str) -> Value {
    Value::Str(v.to_owned())
}

/// Terapkan properti non-default ke textdraw asli (persis Reload
/// upstream: nilai sentinel default tidak diteruskan).
fn apply_props<B: Bridge>(b: &B, player: Option<i32>, real: i32, td: &Td) {
    let (pre, base): (&str, Vec<Value>) = match player {
        Some(pid) => ("PlayerTextDraw", vec![c(pid), c(real)]),
        None => ("TextDraw", vec![c(real)]),
    };
    let sig2 = if player.is_some() { "iiff" } else { "iff" };
    let sig1 = if player.is_some() { "iii" } else { "ii" };
    let call = |suffix: &str, sig: &str, mut extra: Vec<Value>| {
        let mut args = base.clone();
        args.append(&mut extra);
        b.core(&format!("{pre}{suffix}"), sig, &args);
    };
    if td.letter_x != 0.0 || td.letter_y != 0.0 {
        call("LetterSize", sig2, vec![f(td.letter_x), f(td.letter_y)]);
    }
    if td.text_x != 0.0 || td.text_y != 0.0 {
        call("TextSize", sig2, vec![f(td.text_x), f(td.text_y)]);
    }
    if td.alignment != 1 {
        call("Alignment", sig1, vec![c(td.alignment)]);
    }
    if td.color != -2 {
        call("Color", sig1, vec![c(td.color)]);
    }
    if td.use_box != 0 {
        call("UseBox", sig1, vec![c(td.use_box)]);
    }
    if td.box_color != -2 {
        call("BoxColor", sig1, vec![c(td.box_color)]);
    }
    if td.shadow != 2 {
        call("SetShadow", sig1, vec![c(td.shadow)]);
    }
    if td.outline != 0 {
        call("SetOutline", sig1, vec![c(td.outline)]);
    }
    if td.bg_color != -2 {
        call("BackgroundColor", sig1, vec![c(td.bg_color)]);
    }
    if td.font != 1 {
        call("Font", sig1, vec![c(td.font)]);
    }
    if td.proportional != 1 {
        call("SetProportional", sig1, vec![c(td.proportional)]);
    }
    if td.selectable != 0 {
        call("SetSelectable", sig1, vec![c(td.selectable)]);
    }
    if td.font == 5 {
        if td.model != 0 {
            call("SetPreviewModel", sig1, vec![c(td.model)]);
        }
        if td.rot != [0.0; 3] || td.zoom != 1.0 {
            let sig = if player.is_some() { "iiffff" } else { "iffff" };
            call(
                "SetPreviewRot",
                sig,
                vec![f(td.rot[0]), f(td.rot[1]), f(td.rot[2]), f(td.zoom)],
            );
        }
        if td.veh_col != [-2, -2] {
            let sig = if player.is_some() { "iiii" } else { "iii" };
            call("SetPreviewVehCol", sig, vec![c(td.veh_col[0]), c(td.veh_col[1])]);
        }
    }
}

impl Engine {
    fn pool_mut(&mut self, player: Option<i32>) -> &mut Pool {
        match player {
            None => &mut self.global,
            Some(pid) => self.player.entry(pid).or_default(),
        }
    }
    fn get(&self, player: Option<i32>, id: i32) -> Option<&Td> {
        match player {
            None => self.global.map.get(&id),
            Some(pid) => self.player.get(&pid).and_then(|p| p.map.get(&id)),
        }
    }
    fn get_mut(&mut self, player: Option<i32>, id: i32) -> Option<&mut Td> {
        match player {
            None => self.global.map.get_mut(&id),
            Some(pid) => self
                .player
                .get_mut(&pid)
                .and_then(|p| p.map.get_mut(&id)),
        }
    }

    pub fn create(&mut self, player: Option<i32>, x: f32, y: f32, text: String) -> i32 {
        if let Some(pid) = player {
            if !(0..MAX_PLAYERS).contains(&pid) {
                return INVALID_ID;
            }
        }
        self.pool_mut(player).alloc(Td::new(x, y, text))
    }

    /// Materialisasi bila belum; kembalikan real_id.
    fn materialize<B: Bridge>(&mut self, b: &B, player: Option<i32>, id: i32) -> Option<i32> {
        let td = self.get(player, id)?;
        if let Some(real) = td.real_id {
            return Some(real);
        }
        let (x, y, text) = (td.x, td.y, td.text.clone());
        let real = match player {
            None => b.core("TextDrawCreate", "ffs", &[f(x), f(y), s(&text)])?,
            Some(pid) => b.core(
                "CreatePlayerTextDraw",
                "iffs",
                &[c(pid), f(x), f(y), s(&text)],
            )?,
        };
        if real == INVALID_ID || real == 0xFFFF {
            return None;
        }
        let td = self.get_mut(player, id)?;
        td.real_id = Some(real);
        let snapshot = td.clone();
        apply_props(b, player, real, &snapshot);
        Some(real)
    }

    fn dematerialize<B: Bridge>(&mut self, b: &B, player: Option<i32>, id: i32) {
        if let Some(td) = self.get_mut(player, id) {
            if let Some(real) = td.real_id.take() {
                match player {
                    None => {
                        b.core("TextDrawDestroy", "i", &[c(real)]);
                    }
                    Some(pid) => {
                        b.core("PlayerTextDrawDestroy", "ii", &[c(pid), c(real)]);
                    }
                }
            }
        }
    }

    pub fn destroy<B: Bridge>(&mut self, b: &B, player: Option<i32>, id: i32) -> bool {
        if self.get(player, id).is_none() {
            return false;
        }
        self.dematerialize(b, player, id);
        match player {
            None => self.global.remove(id),
            Some(pid) => self.player.get_mut(&pid).and_then(|p| p.remove(id)),
        };
        true
    }

    pub fn show_player<B: Bridge>(&mut self, b: &B, pid: i32, id: i32) -> bool {
        if !self.connected.contains(&pid) || self.get(Some(pid), id).is_none() {
            return false;
        }
        let Some(real) = self.materialize(b, Some(pid), id) else {
            return false;
        };
        b.core("PlayerTextDrawShow", "ii", &[c(pid), c(real)]);
        true
    }

    pub fn hide_player<B: Bridge>(&mut self, b: &B, pid: i32, id: i32) -> bool {
        if self.get(Some(pid), id).is_none() {
            return false;
        }
        self.dematerialize(b, Some(pid), id);
        true
    }

    pub fn show_global_for<B: Bridge>(&mut self, b: &B, pid: i32, id: i32) -> bool {
        if !self.connected.contains(&pid) || self.get(None, id).is_none() {
            return false;
        }
        let Some(real) = self.materialize(b, None, id) else {
            return false;
        };
        if let Some(td) = self.get_mut(None, id) {
            td.visible.insert(pid);
        }
        b.core("TextDrawShowForPlayer", "ii", &[c(pid), c(real)]);
        true
    }

    pub fn hide_global_for<B: Bridge>(&mut self, b: &B, pid: i32, id: i32) -> bool {
        let Some(td) = self.get_mut(None, id) else {
            return false;
        };
        td.visible.remove(&pid);
        let empty = td.visible.is_empty();
        let real = td.real_id;
        if empty {
            self.dematerialize(b, None, id);
        } else if let Some(real) = real {
            b.core("TextDrawHideForPlayer", "ii", &[c(pid), c(real)]);
        }
        true
    }

    pub fn show_global_all<B: Bridge>(&mut self, b: &B, id: i32) -> bool {
        if self.connected.is_empty() || self.get(None, id).is_none() {
            return false;
        }
        let Some(real) = self.materialize(b, None, id) else {
            return false;
        };
        let all: Vec<i32> = self.connected.iter().copied().collect();
        if let Some(td) = self.get_mut(None, id) {
            td.visible.extend(all);
        }
        b.core("TextDrawShowForAll", "i", &[c(real)]);
        true
    }

    pub fn hide_global_all<B: Bridge>(&mut self, b: &B, id: i32) -> bool {
        if self.get(None, id).is_none() {
            return false;
        }
        if let Some(td) = self.get_mut(None, id) {
            td.visible.clear();
        }
        self.dematerialize(b, None, id);
        true
    }

    /// Setter generik: ubah data, teruskan ke core bila termaterialisasi.
    #[allow(clippy::too_many_arguments)]
    pub fn set_prop<B: Bridge>(
        &mut self,
        b: &B,
        player: Option<i32>,
        id: i32,
        apply: impl FnOnce(&mut Td),
        core_suffix: &str,
        core_sig: &str,
        core_extra: Vec<Value>,
    ) -> bool {
        let Some(td) = self.get_mut(player, id) else {
            return false;
        };
        apply(td);
        let real = td.real_id;
        if let Some(real) = real {
            let (pre, mut args) = match player {
                Some(pid) => ("PlayerTextDraw", vec![c(pid), c(real)]),
                None => ("TextDraw", vec![c(real)]),
            };
            args.extend(core_extra);
            b.core(&format!("{pre}{core_suffix}"), core_sig, &args);
        }
        true
    }

    pub fn set_string<B: Bridge>(
        &mut self,
        b: &B,
        player: Option<i32>,
        id: i32,
        text: String,
    ) -> bool {
        let Some(td) = self.get_mut(player, id) else {
            return false;
        };
        td.text = text.clone();
        if let Some(real) = td.real_id {
            match player {
                None => {
                    b.core("TextDrawSetString", "is", &[c(real), s(&text)]);
                }
                Some(pid) => {
                    b.core(
                        "PlayerTextDrawSetString",
                        "iis",
                        &[c(pid), c(real), s(&text)],
                    );
                }
            }
        }
        true
    }

    pub fn set_pos<B: Bridge>(
        &mut self,
        b: &B,
        player: Option<i32>,
        id: i32,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(td) = self.get_mut(player, id) else {
            return false;
        };
        td.x = x;
        td.y = y;
        let was_real = td.real_id.is_some();
        let visible: Vec<i32> = td.visible.iter().copied().collect();
        if !was_real {
            return true;
        }
        self.dematerialize(b, player, id);
        let Some(real) = self.materialize(b, player, id) else {
            return false;
        };
        match player {
            Some(pid) => {
                b.core("PlayerTextDrawShow", "ii", &[c(pid), c(real)]);
            }
            None => {
                for pid in visible {
                    b.core("TextDrawShowForPlayer", "ii", &[c(pid), c(real)]);
                }
            }
        }
        true
    }

    pub fn on_connect(&mut self, pid: i32) {
        self.connected.insert(pid);
    }

    pub fn on_disconnect<B: Bridge>(&mut self, b: &B, pid: i32) {
        self.connected.remove(&pid);
        // Pool per-pemain dibersihkan (real_id ikut hancur bersama
        // slot pemain di core; destroy eksplisit tetap aman).
        if let Some(pool) = self.player.remove(&pid) {
            for (_, td) in pool.map {
                if let Some(real) = td.real_id {
                    b.core("PlayerTextDrawDestroy", "ii", &[c(pid), c(real)]);
                }
            }
        }
        // Visibilitas global: pemain keluar; bila tak ada penonton
        // tersisa, textdraw asli dihancurkan.
        let ids: Vec<i32> = self.global.map.keys().copied().collect();
        for id in ids {
            let empty = match self.global.map.get_mut(&id) {
                Some(td) => {
                    td.visible.remove(&pid);
                    td.visible.is_empty() && td.real_id.is_some()
                }
                None => false,
            };
            if empty {
                self.dematerialize(b, None, id);
            }
        }
    }

    /// Petakan klik id asli -> (scope, id dynamic).
    pub fn click_target(&self, pid: i32, real: i32) -> Option<(Option<i32>, i32)> {
        if let Some(pool) = self.player.get(&pid) {
            for (id, td) in &pool.map {
                if td.real_id == Some(real) {
                    return Some((Some(pid), *id));
                }
            }
        }
        for (id, td) in &self.global.map {
            if td.real_id == Some(real) && td.visible.contains(&pid) {
                return Some((None, *id));
            }
        }
        None
    }
}

/// Format Pawn dasar untuk Create/SetString variadic.
/// `args` = (cell, snapshot string) per argumen variadic.
pub fn pawn_format(fmt: &str, args: &[(i32, String)]) -> String {
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    let mut argi = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= chars.len() {
            out.push('%');
            break;
        }
        if chars[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }
        // flags/lebar/presisi dasar
        let mut spec = String::new();
        while i < chars.len() && "-+ #0123456789.".contains(chars[i]) {
            spec.push(chars[i]);
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let conv = chars[i];
        i += 1;
        let (cell, text) = args.get(argi).cloned().unwrap_or((0, String::new()));
        argi += 1;
        let prec: Option<usize> = spec
            .split('.')
            .nth(1)
            .and_then(|p| p.parse().ok());
        match conv {
            'd' | 'i' => out.push_str(&cell.to_string()),
            'f' => out.push_str(&format!(
                "{:.*}",
                prec.unwrap_or(6),
                f32::from_bits(cell as u32)
            )),
            'x' => out.push_str(&format!("{:x}", cell as u32)),
            'X' => out.push_str(&format!("{:X}", cell as u32)),
            'b' => out.push_str(&format!("{:b}", cell as u32)),
            'c' => {
                if let Some(ch) = char::from_u32(cell as u32) {
                    out.push(ch);
                }
            }
            's' => {
                let t = if text.is_empty() && cell != 0 {
                    String::new()
                } else {
                    text
                };
                match prec {
                    Some(p) => out.push_str(&t.chars().take(p).collect::<String>()),
                    None => out.push_str(&t),
                }
            }
            _ => {
                out.push('%');
                out.push_str(&spec);
                out.push(conv);
                argi = argi.saturating_sub(1);
            }
        }
    }
    out
}

/// Dekode string Pawn dari snapshot cell variadic (packed/unpacked).
fn decode_snapshot(cells: &[i32]) -> String {
    let mut bytes = Vec::new();
    for &cell in cells {
        if cell == 0 {
            break;
        }
        if !(0..=0xFF).contains(&cell) {
            // packed: 4 byte per cell, urutan byte terbalik Pawn
            for shift in [24, 16, 8, 0] {
                let byte = ((cell >> shift) & 0xFF) as u8;
                if byte == 0 {
                    return String::from_utf8_lossy(&bytes).into_owned();
                }
                bytes.push(byte);
            }
        } else {
            bytes.push(cell as u8);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Semua native .inc upstream v2.0.4 (94) + API lama v1.6.2 (44),
/// nama asli terdaftar (alias `= Nama` di .inc), signature token ABI.
pub const NATIVES: &[(&str, &str)] = &[
    ("CreateDynamicTextDraw", "ffsv"),
    ("DestroyDynamicTextDraw", "isi"),
    ("DynamicTextDrawLetterSize", "iffsi"),
    ("DynamicTextDrawTextSize", "iffsi"),
    ("DynamicTextDrawAlignment", "iisi"),
    ("DynamicTextDrawColour", "iisi"),
    ("DynamicTextDrawUseBox", "iisi"),
    ("DynamicTextDrawBoxColour", "iisi"),
    ("DynamicTextDrawSetShadow", "iisi"),
    ("DynamicTextDrawSetOutline", "iisi"),
    ("DynamicTextDrawBackgroundColour", "iisi"),
    ("DynamicTextDrawFont", "iisi"),
    ("DynamicTextDrawSetProportional", "iisi"),
    ("DynamicTextDrawSetSelectable", "iisi"),
    ("DynamicTextDrawShowForPlayer", "iisi"),
    ("DynamicTextDrawHideForPlayer", "iisi"),
    ("DynamicTextDrawShowForAll", "isi"),
    ("DynamicTextDrawHideForAll", "isi"),
    ("DynamicTextDrawSetString", "isv"),
    ("DynamicTextDrawSetPreviewModel", "iisi"),
    ("DynamicTextDrawSetPreviewRot", "iffffsi"),
    ("DynamicTextDrawSetPreviewVehCol", "iiisi"),
    ("IsValidDynamicTextDraw", "i"),
    ("IsDynTextDrawVisibleForPlayer", "iisi"),
    ("DynamicTextDrawGetString", "iS"),
    ("DynamicTextDrawSetPos", "iffsi"),
    ("DynamicTextDrawGetLetterSize", "irrsi"),
    ("DynamicTextDrawGetTextSize", "irrsi"),
    ("DynamicTextDrawGetPos", "irrsi"),
    ("DynamicTextDrawGetColour", "isi"),
    ("DynamicTextDrawGetBoxColour", "isi"),
    ("DynamicTextDrawGetBackgroundCo", "isi"),
    ("DynamicTextDrawGetShadow", "isi"),
    ("DynamicTextDrawGetOutline", "isi"),
    ("DynamicTextDrawGetFont", "isi"),
    ("DynamicTextDrawIsBox", "isi"),
    ("DynamicTextDrawIsProportional", "isi"),
    ("DynamicTextDrawIsSelectable", "isi"),
    ("DynamicTextDrawGetAlignment", "isi"),
    ("DynamicTextDrawGetPreviewModel", "isi"),
    ("DynamicTextDrawGetPreviewRot", "irrrrsi"),
    ("DynamicTextDrawGetPreviewVehCo", "irrsi"),
    ("DynamicTextDrawGetRealID", "irsi"),
    ("DynamicTextDrawGetSize", ""),
    ("CreateDynamicPlayerTextDraw", "iffsv"),
    ("DestroyDynamicPlayerTextDraw", "iisi"),
    ("DynamicPlayerTextDrawLetterSize", "iiffsi"),
    ("DynamicPlayerTextDrawTextSize", "iiffsi"),
    ("DynamicPlayerTextDrawAlignment", "iiisi"),
    ("DynamicPlayerTextDrawColour", "iiisi"),
    ("DynamicPlayerTextDrawUseBox", "iiisi"),
    ("DynamicPlayerTextDrawBoxColor", "iiisi"),
    ("DynamicPlayerTextDrawSetShadow", "iiisi"),
    ("DynamicPlayerTextDrawSetOutline", "iiisi"),
    ("DynamicPlayerTextDrawBGColour", "iiisi"),
    ("DynamicPlayerTextDrawFont", "iiisi"),
    ("DynPlayerTextSetProportional", "iiisi"),
    ("DynamicPlayerTextDrawSelectable", "iiisi"),
    ("DynamicPlayerTextDrawShow", "iisi"),
    ("DynamicPlayerTextDrawHide", "iisi"),
    ("DynamicPlayerTextDrawSetString", "iisv"),
    ("DynamicPlayerTextDrawSetPrevMdl", "iiisi"),
    ("DynamicPlayerTextDrawSetPrevRot", "iiffffsi"),
    ("DynamicPlayerTextDrawPrevVehCol", "iiiisi"),
    ("IsValidDynamicPlayerTextDraw", "ii"),
    ("IsDynamicPlayerTextDrawVisible", "iisi"),
    ("DynamicPlayerTextDrawGetString", "iiS"),
    ("DynamicPlayerTextDrawSetPos", "iiffsi"),
    ("DynPlayerTextDrawGetLetterSize", "iirrsi"),
    ("DynPlayerTextDrawGetTextSize", "iirrsi"),
    ("DynamicPlayerTextDrawGetPos", "iirrsi"),
    ("DynamicPlayerTextDrawGetColour", "iisi"),
    ("DynamicPlayerTextDrawGetBoxCol", "iisi"),
    ("DynPlayerTextDrawGetBGColour", "iisi"),
    ("DynamicPlayerTextDrawGetShadow", "iisi"),
    ("DynamicPlayerTextDrawGetOutline", "iisi"),
    ("DynamicPlayerTextDrawGetFont", "iisi"),
    ("DynamicPlayerTextDrawIsBox", "iisi"),
    ("DynPlayerTextDrawIsProportional", "iisi"),
    ("DynPlayerTextDrawIsSelectable", "iisi"),
    ("DynPlayerTextDrawGetAlignment", "iisi"),
    ("DynPlayerTextDrawGetPreviewMdl", "iisi"),
    ("DynPlayerTextDrawGetPreviewRot", "iirrrrsi"),
    ("DynPlayerTextDrawGetPrevVehCol", "iirrsi"),
    ("PlayerTextDrawGetRealID", "iirsi"),
    ("PlayerTextDrawGetSize", "i"),
    ("DynamicTextDraw_SetIntData", "iiiii"),
    ("DynamicTextDraw_GetIntData", "iiii"),
    ("DynamicTextDraw_ClearIntData", "iii"),
    ("DynamicTextDraw_SetFloatData", "iifi"),
    ("DynamicTextDraw_GetFloatData", "iii"),
    ("DynamicTextDraw_SetArrayData", "iibii"),
    ("DynamicTextDraw_GetArrayData", "iibii"),
    ("DynamicTextDraw_ClearArrayData", "iii"),
    ("CreatePTextdraw", "iffs"),
    ("DestroyPTextdraw", "ii"),
    ("PTextLetterSize", "iiff"),
    ("PTextSize", "iiff"),
    ("PTextAlignment", "iii"),
    ("PTextColor", "iii"),
    ("PTextUseBox", "iii"),
    ("PTextBoxColor", "iii"),
    ("PTextShadow", "iii"),
    ("PTextOutline", "iii"),
    ("PTextBGColor", "iii"),
    ("PTextFont", "iii"),
    ("PTextProportional", "iii"),
    ("PTextSelectable", "iii"),
    ("PTextShow", "ii"),
    ("PTextHide", "ii"),
    ("PTextSetString", "iis"),
    ("PTextPreviewModel", "iii"),
    ("PTextPreviewRot", "iiffff"),
    ("PTextPreviewVehCol", "iiii"),
    ("IsValidPlayerTextDraw", "ii"),
    ("IsPlayerTextDrawVisible", "ii"),
    ("PlayerTextDrawGetString", "iiS"),
    ("PlayerTextDrawSetPos", "iiff"),
    ("PlayerTextDrawGetLetterSize", "iirr"),
    ("PlayerTextDrawGetTextSize", "iirr"),
    ("PlayerTextDrawGetPos", "iirr"),
    ("PlayerTextDrawGetColor", "ii"),
    ("PlayerTextDrawGetBoxColor", "ii"),
    ("PlayerTextDrawGetBackgroundCol", "ii"),
    ("PlayerTextDrawGetShadow", "ii"),
    ("PlayerTextDrawGetOutline", "ii"),
    ("PlayerTextDrawGetFont", "ii"),
    ("PlayerTextDrawIsBox", "ii"),
    ("PlayerTextDrawIsProportional", "ii"),
    ("PlayerTextDrawIsSelectable", "ii"),
    ("PlayerTextDrawGetAlignment", "ii"),
    ("PlayerTextDrawGetPreviewModel", "ii"),
    ("PlayerTextDrawGetPreviewRot", "iirrrr"),
    ("PlayerTextDrawGetPreviewVehCol", "iirr"),
    ("PlayerTextDrawSetExtraID", "iiii"),
    ("PlayerTextDrawGetExtraID", "iii"),
    ("PlayerTextDrawResetExtraID", "ii"),
    ("PlayerTextDrawTotalCreate", "i"),
    ("TDLogger__", "si"),
];

pub const FORWARDS: &[&str] = &[
    "OnCancelDynamicTextDraw",
    "OnClickDynamicTextDraw",
    "OnClickDynamicPlayerTextDraw",
    "ClickDynamicPlayerTextdraw",
    "OnPlayerClickDynamicTextdraw",
    "OnDynamicPlayerTextdrawClicked",
];

type State = Arc<Mutex<Engine>>;

fn variadic_args(call: &NativeCall, from: usize) -> Vec<(i32, String)> {
    (from..call.arg_count())
        .map(|i| (call.cell(i), decode_snapshot(&call.array(i))))
        .collect()
}

/// Normalisasi nama native -> (scope player?, aksi).
/// Scope: None=global, Some(())=per-pemain (playerid arg0).
fn classify(name: &str) -> (bool, &'static str) {
    // API lama v1.6.2: semua per-pemain.
    let old: &[(&str, &str)] = &[
        ("CreatePTextdraw", "create"),
        ("DestroyPTextdraw", "destroy"),
        ("PTextLetterSize", "letter"),
        ("PTextSize", "textsize"),
        ("PTextAlignment", "align"),
        ("PTextColor", "color"),
        ("PTextUseBox", "usebox"),
        ("PTextBoxColor", "boxcolor"),
        ("PTextShadow", "shadow"),
        ("PTextOutline", "outline"),
        ("PTextBGColor", "bgcolor"),
        ("PTextFont", "font"),
        ("PTextProportional", "prop"),
        ("PTextSelectable", "select"),
        ("PTextShow", "show"),
        ("PTextHide", "hide"),
        ("PTextSetString", "setstring"),
        ("PTextPreviewModel", "model"),
        ("PTextPreviewRot", "rot"),
        ("PTextPreviewVehCol", "vehcol"),
        ("IsValidPlayerTextDraw", "valid"),
        ("IsPlayerTextDrawVisible", "visible"),
        ("PlayerTextDrawGetString", "getstring"),
        ("PlayerTextDrawSetPos", "setpos"),
        ("PlayerTextDrawGetLetterSize", "getletter"),
        ("PlayerTextDrawGetTextSize", "gettextsize"),
        ("PlayerTextDrawGetPos", "getpos"),
        ("PlayerTextDrawGetColor", "getcolor"),
        ("PlayerTextDrawGetBoxColor", "getboxcolor"),
        ("PlayerTextDrawGetBackgroundCol", "getbgcolor"),
        ("PlayerTextDrawGetShadow", "getshadow"),
        ("PlayerTextDrawGetOutline", "getoutline"),
        ("PlayerTextDrawGetFont", "getfont"),
        ("PlayerTextDrawIsBox", "isbox"),
        ("PlayerTextDrawIsProportional", "isprop"),
        ("PlayerTextDrawIsSelectable", "isselect"),
        ("PlayerTextDrawGetAlignment", "getalign"),
        ("PlayerTextDrawGetPreviewModel", "getmodel"),
        ("PlayerTextDrawGetPreviewRot", "getrot"),
        ("PlayerTextDrawGetPreviewVehCol", "getvehcol"),
        ("PlayerTextDrawSetExtraID", "setextra"),
        ("PlayerTextDrawGetExtraID", "getextra"),
        ("PlayerTextDrawResetExtraID", "resetextra"),
        ("PlayerTextDrawTotalCreate", "totalcreate"),
    ];
    for (n, a) in old {
        if name == *n {
            return (true, a);
        }
    }
    // API v2 global.
    let global: &[(&str, &str)] = &[
        ("CreateDynamicTextDraw", "create"),
        ("DestroyDynamicTextDraw", "destroy"),
        ("DynamicTextDrawLetterSize", "letter"),
        ("DynamicTextDrawTextSize", "textsize"),
        ("DynamicTextDrawAlignment", "align"),
        ("DynamicTextDrawColour", "color"),
        ("DynamicTextDrawUseBox", "usebox"),
        ("DynamicTextDrawBoxColour", "boxcolor"),
        ("DynamicTextDrawSetShadow", "shadow"),
        ("DynamicTextDrawSetOutline", "outline"),
        ("DynamicTextDrawBackgroundColour", "bgcolor"),
        ("DynamicTextDrawFont", "font"),
        ("DynamicTextDrawSetProportional", "prop"),
        ("DynamicTextDrawSetSelectable", "select"),
        ("DynamicTextDrawSetString", "setstring"),
        ("DynamicTextDrawSetPreviewModel", "model"),
        ("DynamicTextDrawSetPreviewRot", "rot"),
        ("DynamicTextDrawSetPreviewVehCol", "vehcol"),
        ("IsValidDynamicTextDraw", "valid"),
        ("DynamicTextDrawGetString", "getstring"),
        ("DynamicTextDrawSetPos", "setpos"),
        ("DynamicTextDrawGetLetterSize", "getletter"),
        ("DynamicTextDrawGetTextSize", "gettextsize"),
        ("DynamicTextDrawGetPos", "getpos"),
        ("DynamicTextDrawGetColour", "getcolor"),
        ("DynamicTextDrawGetBoxColour", "getboxcolor"),
        ("DynamicTextDrawGetBackgroundCo", "getbgcolor"),
        ("DynamicTextDrawGetShadow", "getshadow"),
        ("DynamicTextDrawGetOutline", "getoutline"),
        ("DynamicTextDrawGetFont", "getfont"),
        ("DynamicTextDrawIsBox", "isbox"),
        ("DynamicTextDrawIsProportional", "isprop"),
        ("DynamicTextDrawIsSelectable", "isselect"),
        ("DynamicTextDrawGetAlignment", "getalign"),
        ("DynamicTextDrawGetPreviewModel", "getmodel"),
        ("DynamicTextDrawGetPreviewRot", "getrot"),
        ("DynamicTextDrawGetPreviewVehCo", "getvehcol"),
        ("DynamicTextDrawGetRealID", "getrealid"),
        ("DynamicTextDrawGetSize", "getsize"),
    ];
    for (n, a) in global {
        if name == *n {
            return (false, a);
        }
    }
    // API v2 per-pemain.
    let player: &[(&str, &str)] = &[
        ("CreateDynamicPlayerTextDraw", "create"),
        ("DestroyDynamicPlayerTextDraw", "destroy"),
        ("DynamicPlayerTextDrawLetterSize", "letter"),
        ("DynamicPlayerTextDrawTextSize", "textsize"),
        ("DynamicPlayerTextDrawAlignment", "align"),
        ("DynamicPlayerTextDrawColour", "color"),
        ("DynamicPlayerTextDrawUseBox", "usebox"),
        ("DynamicPlayerTextDrawBoxColor", "boxcolor"),
        ("DynamicPlayerTextDrawSetShadow", "shadow"),
        ("DynamicPlayerTextDrawSetOutline", "outline"),
        ("DynamicPlayerTextDrawBGColour", "bgcolor"),
        ("DynamicPlayerTextDrawFont", "font"),
        ("DynPlayerTextSetProportional", "prop"),
        ("DynamicPlayerTextDrawSelectable", "select"),
        ("DynamicPlayerTextDrawShow", "show"),
        ("DynamicPlayerTextDrawHide", "hide"),
        ("DynamicPlayerTextDrawSetString", "setstring"),
        ("DynamicPlayerTextDrawSetPrevMdl", "model"),
        ("DynamicPlayerTextDrawSetPrevRot", "rot"),
        ("DynamicPlayerTextDrawPrevVehCol", "vehcol"),
        ("IsValidDynamicPlayerTextDraw", "valid"),
        ("IsDynamicPlayerTextDrawVisible", "visible"),
        ("DynamicPlayerTextDrawGetString", "getstring"),
        ("DynamicPlayerTextDrawSetPos", "setpos"),
        ("DynPlayerTextDrawGetLetterSize", "getletter"),
        ("DynPlayerTextDrawGetTextSize", "gettextsize"),
        ("DynamicPlayerTextDrawGetPos", "getpos"),
        ("DynamicPlayerTextDrawGetColour", "getcolor"),
        ("DynamicPlayerTextDrawGetBoxCol", "getboxcolor"),
        ("DynPlayerTextDrawGetBGColour", "getbgcolor"),
        ("DynamicPlayerTextDrawGetShadow", "getshadow"),
        ("DynamicPlayerTextDrawGetOutline", "getoutline"),
        ("DynamicPlayerTextDrawGetFont", "getfont"),
        ("DynamicPlayerTextDrawIsBox", "isbox"),
        ("DynPlayerTextDrawIsProportional", "isprop"),
        ("DynPlayerTextDrawIsSelectable", "isselect"),
        ("DynPlayerTextDrawGetAlignment", "getalign"),
        ("DynPlayerTextDrawGetPreviewMdl", "getmodel"),
        ("DynPlayerTextDrawGetPreviewRot", "getrot"),
        ("DynPlayerTextDrawGetPrevVehCol", "getvehcol"),
        ("PlayerTextDrawGetRealID", "getrealid"),
        ("PlayerTextDrawGetSize", "getsize"),
    ];
    for (n, a) in player {
        if name == *n {
            return (true, a);
        }
    }
    (false, "")
}

fn handle(call: &mut NativeCall, state: &State, name: &str) -> i32 {
    let host = call.host();
    // Native khusus dulu.
    match name {
        "TDLogger__" => return 1,
        "DynamicTextDrawShowForPlayer" => {
            let mut e = state.lock().unwrap();
            return e.show_global_for(&host, call.cell(0), call.cell(1)) as i32;
        }
        "DynamicTextDrawHideForPlayer" => {
            let mut e = state.lock().unwrap();
            return e.hide_global_for(&host, call.cell(0), call.cell(1)) as i32;
        }
        "DynamicTextDrawShowForAll" => {
            let mut e = state.lock().unwrap();
            return e.show_global_all(&host, call.cell(0)) as i32;
        }
        "DynamicTextDrawHideForAll" => {
            let mut e = state.lock().unwrap();
            return e.hide_global_all(&host, call.cell(0)) as i32;
        }
        "IsDynTextDrawVisibleForPlayer" => {
            let e = state.lock().unwrap();
            let (pid, id) = (call.cell(0), call.cell(1));
            return e
                .get(None, id)
                .is_some_and(|td| td.visible.contains(&pid)) as i32;
        }
        _ if name.starts_with("DynamicTextDraw_") => {
            return handle_data(call, state, name);
        }
        _ => {}
    }

    let (is_player, action) = classify(name);
    if action.is_empty() {
        return 0;
    }
    // Indeks argumen: player pid=0,id=1,rest=2..; global id=0,rest=1..
    let pid = if is_player { call.cell(0) } else { -1 };
    let scope = if is_player { Some(pid) } else { None };
    let id = if is_player { call.cell(1) } else { call.cell(0) };
    let r = if is_player { 2 } else { 1 }; // argumen pertama sesudah id
    let sig2 = if is_player { "iiff" } else { "iff" };
    let sig1 = if is_player { "iii" } else { "ii" };
    let mut e = state.lock().unwrap();
    match action {
        "create" => {
            // global: x0 y1 fmt2 var3.. ; player: pid0 x1 y2 fmt3 var4..
            let (x, y, fmt_i) = if is_player {
                (call.float(1), call.float(2), 3)
            } else {
                (call.float(0), call.float(1), 2)
            };
            let fmt = call.string(fmt_i);
            let text = if call.arg_count() > fmt_i + 1 {
                pawn_format(&fmt, &variadic_args(call, fmt_i + 1))
            } else {
                fmt
            };
            e.create(scope, x, y, text)
        }
        "destroy" => e.destroy(&host, scope, id) as i32,
        "show" => e.show_player(&host, pid, id) as i32,
        "hide" => e.hide_player(&host, pid, id) as i32,
        "valid" => e.get(scope, id).is_some() as i32,
        "visible" => e
            .get(scope, id)
            .is_some_and(|td| td.real_id.is_some()) as i32,
        "getsize" => match scope {
            None => e.global.map.len() as i32,
            Some(p) => e.player.get(&p).map_or(0, |pool| pool.map.len() as i32),
        },
        "totalcreate" => e
            .player
            .get(&pid)
            .map_or(0, |pool| pool.total_created),
        "letter" => {
            let (x, y) = (call.float(r), call.float(r + 1));
            e.set_prop(&host, scope, id, |td| {
                td.letter_x = x;
                td.letter_y = y;
            }, "LetterSize", sig2, vec![f(x), f(y)]) as i32
        }
        "textsize" => {
            let (x, y) = (call.float(r), call.float(r + 1));
            e.set_prop(&host, scope, id, |td| {
                td.text_x = x;
                td.text_y = y;
            }, "TextSize", sig2, vec![f(x), f(y)]) as i32
        }
        "align" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.alignment = v, "Alignment", sig1, vec![c(v)]) as i32
        }
        "color" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.color = v, "Color", sig1, vec![c(v)]) as i32
        }
        "usebox" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.use_box = v, "UseBox", sig1, vec![c(v)]) as i32
        }
        "boxcolor" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.box_color = v, "BoxColor", sig1, vec![c(v)]) as i32
        }
        "shadow" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.shadow = v, "SetShadow", sig1, vec![c(v)]) as i32
        }
        "outline" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.outline = v, "SetOutline", sig1, vec![c(v)]) as i32
        }
        "bgcolor" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.bg_color = v, "BackgroundColor", sig1, vec![c(v)]) as i32
        }
        "font" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.font = v, "Font", sig1, vec![c(v)]) as i32
        }
        "prop" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.proportional = v, "SetProportional", sig1, vec![c(v)]) as i32
        }
        "select" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.selectable = v, "SetSelectable", sig1, vec![c(v)]) as i32
        }
        "model" => {
            let v = call.cell(r);
            e.set_prop(&host, scope, id, |td| td.model = v, "SetPreviewModel", sig1, vec![c(v)]) as i32
        }
        "rot" => {
            let (x, y, z, zoom) = (
                call.float(r),
                call.float(r + 1),
                call.float(r + 2),
                call.float(r + 3),
            );
            let sig = if is_player { "iiffff" } else { "iffff" };
            e.set_prop(&host, scope, id, |td| {
                td.rot = [x, y, z];
                td.zoom = zoom;
            }, "SetPreviewRot", sig, vec![f(x), f(y), f(z), f(zoom)]) as i32
        }
        "vehcol" => {
            let (a, b) = (call.cell(r), call.cell(r + 1));
            let sig = if is_player { "iiii" } else { "iii" };
            e.set_prop(&host, scope, id, |td| td.veh_col = [a, b], "SetPreviewVehCol", sig, vec![c(a), c(b)]) as i32
        }
        "setstring" => {
            let fmt = call.string(r);
            let text = if call.arg_count() > r + 1 {
                pawn_format(&fmt, &variadic_args(call, r + 1))
            } else {
                fmt
            };
            e.set_string(&host, scope, id, text) as i32
        }
        "setpos" => {
            let (x, y) = (call.float(r), call.float(r + 1));
            e.set_pos(&host, scope, id, x, y) as i32
        }
        "getstring" => {
            let text = e.get(scope, id).map(|td| td.text.clone());
            match text {
                Some(t) => {
                    call.write_string(r, &t);
                    1
                }
                None => 0,
            }
        }
        "getletter" | "gettextsize" | "getpos" => {
            let v = e.get(scope, id).map(|td| match action {
                "getletter" => (td.letter_x, td.letter_y),
                "gettextsize" => (td.text_x, td.text_y),
                _ => (td.x, td.y),
            });
            match v {
                Some((x, y)) => {
                    call.write_ref(r, x.to_bits() as i32);
                    call.write_ref(r + 1, y.to_bits() as i32);
                    1
                }
                None => 0,
            }
        }
        "getrot" => {
            let v = e.get(scope, id).map(|td| (td.rot, td.zoom));
            match v {
                Some((rot, zoom)) => {
                    for (i, val) in rot.iter().chain([&zoom]).enumerate() {
                        call.write_ref(r + i, val.to_bits() as i32);
                    }
                    1
                }
                None => 0,
            }
        }
        "getvehcol" => {
            let v = e.get(scope, id).map(|td| td.veh_col);
            match v {
                Some([a, b]) => {
                    call.write_ref(r, a);
                    call.write_ref(r + 1, b);
                    1
                }
                None => 0,
            }
        }
        "getrealid" => {
            let v = e.get(scope, id).map(|td| td.real_id.unwrap_or(INVALID_ID));
            match v {
                Some(real) => {
                    call.write_ref(r, real);
                    1
                }
                None => 0,
            }
        }
        "setextra" => {
            let (index, value) = (call.cell(r), call.cell(r + 1));
            match e.get_mut(scope, id) {
                Some(td) => {
                    td.extra.insert(index, value);
                    1
                }
                None => 0,
            }
        }
        "getextra" => {
            let index = call.cell(r);
            e.get(scope, id)
                .and_then(|td| td.extra.get(&index).copied())
                .unwrap_or(0)
        }
        "resetextra" => match e.get_mut(scope, id) {
            Some(td) => {
                td.extra.clear();
                1
            }
            None => 0,
        },
        // Getter cell sederhana.
        _ => {
            let Some(td) = e.get(scope, id) else {
                return 0;
            };
            match action {
                "getcolor" => td.color,
                "getboxcolor" => td.box_color,
                "getbgcolor" => td.bg_color,
                "getshadow" => td.shadow,
                "getoutline" => td.outline,
                "getfont" => td.font,
                "isbox" => td.use_box,
                "isprop" => td.proportional,
                "isselect" => td.selectable,
                "getalign" => td.alignment,
                "getmodel" => td.model,
                _ => 0,
            }
        }
    }
}

/// Native data DynamicTextDraw_*Data(type, textid, ...).
fn handle_data(call: &mut NativeCall, state: &State, name: &str) -> i32 {
    let ty = call.cell(0);
    let id = call.cell(1);
    let mut e = state.lock().unwrap();
    // playerid posisi tergantung native; untuk array data variadic:
    // arg2=snapshot array, arg3=playerid, arg4=max.
    let pid = match name {
        "DynamicTextDraw_SetIntData" => call.cell(4),
        "DynamicTextDraw_GetIntData" => call.cell(3),
        "DynamicTextDraw_ClearIntData" | "DynamicTextDraw_ClearArrayData" => call.cell(2),
        "DynamicTextDraw_SetFloatData" => call.cell(3),
        "DynamicTextDraw_GetFloatData" => call.cell(2),
        "DynamicTextDraw_SetArrayData" | "DynamicTextDraw_GetArrayData" => call.cell(3),
        _ => -1,
    };
    let scope = match ty {
        0 => None,
        1 => {
            if !(0..MAX_PLAYERS).contains(&pid) {
                return 0;
            }
            Some(pid)
        }
        _ => return 0,
    };
    match name {
        "DynamicTextDraw_SetIntData" => {
            let (index, value) = (call.cell(2), call.cell(3));
            match e.get_mut(scope, id) {
                Some(td) => {
                    td.extra.insert(index, value);
                    1
                }
                None => 0,
            }
        }
        "DynamicTextDraw_GetIntData" => {
            let index = call.cell(2);
            e.get(scope, id)
                .and_then(|td| td.extra.get(&index).copied())
                .unwrap_or(0)
        }
        "DynamicTextDraw_ClearIntData" => match e.get_mut(scope, id) {
            Some(td) => {
                td.extra.clear();
                1
            }
            None => 0,
        },
        "DynamicTextDraw_SetFloatData" => {
            let v = call.float(2);
            match e.get_mut(scope, id) {
                Some(td) => {
                    td.float_data = v;
                    1
                }
                None => 0,
            }
        }
        "DynamicTextDraw_GetFloatData" => e
            .get(scope, id)
            .map(|td| td.float_data.to_bits() as i32)
            .unwrap_or(0),
        "DynamicTextDraw_SetArrayData" => {
            let max = call.cell(4).max(0) as usize;
            let cells: Vec<i32> = call.array(2).into_iter().take(max).collect();
            match e.get_mut(scope, id) {
                Some(td) => {
                    td.array_data = cells;
                    1
                }
                None => 0,
            }
        }
        "DynamicTextDraw_GetArrayData" => {
            let max = call.cell(4).max(0) as usize;
            let cells = e.get(scope, id).map(|td| {
                td.array_data.iter().copied().take(max).collect::<Vec<_>>()
            });
            match cells {
                Some(cells) => {
                    call.write_array(2, &cells);
                    1
                }
                None => 0,
            }
        }
        "DynamicTextDraw_ClearArrayData" => match e.get_mut(scope, id) {
            Some(td) => {
                td.array_data.clear();
                1
            }
            None => 0,
        },
        _ => 0,
    }
}

#[derive(Default)]
pub struct TextDrawStreamerPlugin {
    state: State,
}

impl Plugin for TextDrawStreamerPlugin {
    fn name(&self) -> &'static str {
        "textdraw-streamer"
    }
    fn version(&self) -> &'static str {
        "2.0.4-rust"
    }
    fn capabilities(&self) -> u64 {
        samp_plugin_sdk::abi::CAP_FORWARD
            | samp_plugin_sdk::abi::CAP_ENTITY_READ
            | samp_plugin_sdk::abi::CAP_PLAYER_EVENT
    }
    fn on_load(&mut self, host: &Host) -> Result<(), String> {
        let mut skipped = 0;
        for (name, sig) in NATIVES {
            let state = self.state.clone();
            let name = *name;
            // 20 nama getter API lama sama dengan native YSF;
            // plugin yang termuat duluan menang (persis ekosistem
            // asli), sisanya dilewati bukan menggagalkan load.
            if host
                .register_native(name, sig, move |call| handle(call, &state, name))
                .is_err()
            {
                skipped += 1;
            }
        }
        if skipped > 0 {
            host.log_warn(&format!(
                "textdraw-streamer: {skipped} native dilewati (sudah terdaftar plugin lain, mis. YSF)"
            ));
        }
        host.log_info(
            "textdraw-streamer v2.0.4 (Rust) loaded - 94 native Dynamic* + 44 native lama v1.6.2",
        );
        Ok(())
    }
    fn on_player_event(&mut self, host: &Host, kind: u32, playerid: i32, arg: i32) {
        use samp_plugin_sdk::abi::{
            PLAYER_EVENT_CLICK_TEXTDRAW, PLAYER_EVENT_CONNECT, PLAYER_EVENT_DISCONNECT,
        };
        match kind {
            PLAYER_EVENT_CONNECT => {
                self.state.lock().unwrap().on_connect(playerid);
            }
            PLAYER_EVENT_DISCONNECT => {
                self.state.lock().unwrap().on_disconnect(host, playerid);
            }
            PLAYER_EVENT_CLICK_TEXTDRAW => {
                if arg == 0xFFFF {
                    let _ = host.call_forward(
                        ForwardTarget::All,
                        "OnCancelDynamicTextDraw",
                        "i",
                        &[Value::Cell(playerid)],
                    );
                    let _ = host.call_forward(
                        ForwardTarget::All,
                        "OnClickDynamicTextDraw",
                        "ii",
                        &[Value::Cell(playerid), Value::Cell(INVALID_ID)],
                    );
                    return;
                }
                let target = self.state.lock().unwrap().click_target(playerid, arg);
                match target {
                    Some((Some(_), dyn_id)) => {
                        for fwd in [
                            "OnClickDynamicPlayerTextDraw",
                            "ClickDynamicPlayerTextdraw",
                            "OnPlayerClickDynamicTextdraw",
                            "OnDynamicPlayerTextdrawClicked",
                        ] {
                            let _ = host.call_forward(
                                ForwardTarget::All,
                                fwd,
                                "ii",
                                &[Value::Cell(playerid), Value::Cell(dyn_id)],
                            );
                        }
                    }
                    Some((None, dyn_id)) => {
                        let _ = host.call_forward(
                            ForwardTarget::All,
                            "OnClickDynamicTextDraw",
                            "ii",
                            &[Value::Cell(playerid), Value::Cell(dyn_id)],
                        );
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(feature = "export")]
export_plugin!(TextDrawStreamerPlugin);

#[cfg(test)]
#[allow(clippy::manual_inspect)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Mock core: pool global 2048, per-pemain 256, catat panggilan.
    #[derive(Default)]
    struct Mock {
        global_used: RefCell<HashSet<i32>>,
        player_used: RefCell<HashMap<i32, HashSet<i32>>>,
        calls: RefCell<Vec<String>>,
    }
    impl Bridge for Mock {
        fn core(&self, name: &str, _sig: &str, args: &[Value]) -> Option<i32> {
            self.calls.borrow_mut().push(name.to_owned());
            let cell = |i: usize| match args.get(i) {
                Some(Value::Cell(v)) => *v,
                _ => 0,
            };
            match name {
                "TextDrawCreate" => {
                    let mut used = self.global_used.borrow_mut();
                    (0..2048).find(|id| !used.contains(id)).map(|id| {
                        used.insert(id);
                        id
                    }).or(Some(0xFFFF))
                }
                "TextDrawDestroy" => {
                    self.global_used.borrow_mut().remove(&cell(0));
                    Some(1)
                }
                "CreatePlayerTextDraw" => {
                    let mut all = self.player_used.borrow_mut();
                    let used = all.entry(cell(0)).or_default();
                    (0..256).find(|id| !used.contains(id)).map(|id| {
                        used.insert(id);
                        id
                    }).or(Some(0xFFFF))
                }
                "PlayerTextDrawDestroy" => {
                    if let Some(used) = self.player_used.borrow_mut().get_mut(&cell(0)) {
                        used.remove(&cell(1));
                    }
                    Some(1)
                }
                _ => Some(1),
            }
        }
    }

    #[test]
    fn natives_138_plus_logger() {
        assert_eq!(NATIVES.len(), 139);
        let names: HashSet<_> = NATIVES.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), 139);
        for (n, sig) in NATIVES {
            assert!(samp_plugin_sdk::abi::parse_signature(sig).is_ok(), "{n} {sig}");
            let (_, action) = classify(n);
            assert!(
                !action.is_empty()
                    || n.starts_with("DynamicTextDraw_")
                    || matches!(
                        *n,
                        "TDLogger__"
                            | "DynamicTextDrawShowForPlayer"
                            | "DynamicTextDrawHideForPlayer"
                            | "DynamicTextDrawShowForAll"
                            | "DynamicTextDrawHideForAll"
                            | "IsDynTextDrawVisibleForPlayer"
                    ),
                "{n} tanpa aksi"
            );
        }
    }

    #[test]
    fn global_lebih_2048_materialisasi_saat_show() {
        let mock = Mock::default();
        let mut e = Engine::default();
        e.on_connect(0);
        let ids: Vec<i32> = (0..3000)
            .map(|i| e.create(None, 1.0, 2.0, format!("td{i}")))
            .collect();
        assert_eq!(ids[0], 1);
        assert_eq!(ids[2999], 3000);
        // Belum ada yang termaterialisasi.
        assert_eq!(mock.global_used.borrow().len(), 0);
        // Show 2048 pertama: pool asli penuh persis.
        for id in &ids[..2048] {
            assert!(e.show_global_for(&mock, 0, *id));
        }
        assert_eq!(mock.global_used.borrow().len(), 2048);
        // Ke-2049 gagal materialisasi (pool asli habis).
        assert!(!e.show_global_for(&mock, 0, ids[2048]));
        // Hide satu -> slot bebas -> yang tadi gagal kini bisa.
        assert!(e.hide_global_for(&mock, 0, ids[0]));
        assert_eq!(mock.global_used.borrow().len(), 2047);
        assert!(e.show_global_for(&mock, 0, ids[2048]));
        // Destroy dynamic membebaskan id dynamic untuk dipakai ulang.
        assert!(e.destroy(&mock, None, ids[1]));
        assert_eq!(e.create(None, 0.0, 0.0, "baru".into()), ids[1]);
    }

    #[test]
    fn player_lebih_256_dan_disconnect_cleanup() {
        let mock = Mock::default();
        let mut e = Engine::default();
        e.on_connect(3);
        let ids: Vec<i32> = (0..400)
            .map(|_| e.create(Some(3), 0.0, 0.0, "x".into()))
            .collect();
        for id in &ids[..256] {
            assert!(e.show_player(&mock, 3, *id));
        }
        assert!(!e.show_player(&mock, 3, ids[256]));
        assert!(e.hide_player(&mock, 3, ids[0]));
        assert!(e.show_player(&mock, 3, ids[256]));
        // Setter saat termaterialisasi diteruskan ke core.
        let before = mock.calls.borrow().len();
        assert!(e.set_string(&mock, Some(3), ids[1], "halo".into()));
        assert!(mock.calls.borrow()[before..]
            .iter()
            .any(|n| n == "PlayerTextDrawSetString"));
        // Klik memetakan real -> dynamic.
        let real = e.get(Some(3), ids[1]).unwrap().real_id.unwrap();
        assert_eq!(e.click_target(3, real), Some((Some(3), ids[1])));
        // Disconnect: pool pemain bersih, global visible bersih.
        let g = e.create(None, 0.0, 0.0, "g".into());
        assert!(e.show_global_for(&mock, 3, g));
        e.on_disconnect(&mock, 3);
        assert!(!e.player.contains_key(&3));
        assert!(e.get(None, g).unwrap().visible.is_empty());
        assert!(e.get(None, g).unwrap().real_id.is_none());
        // Show sesudah disconnect ditolak.
        assert!(!e.show_player(&mock, 3, ids[1]));
    }

    #[test]
    fn format_dan_snapshot() {
        let args = vec![
            (42, String::new()),
            (1.5f32.to_bits() as i32, String::new()),
            (0, "dunia".to_owned()),
        ];
        assert_eq!(pawn_format("halo %d %.1f %s %%", &args), "halo 42 1.5 dunia %");
        // unpacked
        assert_eq!(decode_snapshot(&[104, 105, 0, 120]), "hi");
        // packed "hi" = 'h'<<24|'i'<<16
        assert_eq!(decode_snapshot(&[(104 << 24) | (105 << 16)]), "hi");
    }
}
