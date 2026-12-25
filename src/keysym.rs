//! Unicode scalar <-> X11/GDK keysym conversions, case folding, and keyval names.

use std::sync::OnceLock;

pub const KEYVAL_VOID_SYMBOL: u32 = 0x00ff_ffff;
const UNICODE_KEYVAL_PREFIX: u32 = 0x0100_0000;
const UNICODE_KEYVAL_MASK: u32 = 0xff00_0000;
const UNICODE_SCALAR_MASK: u32 = 0x00ff_ffff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyvalCase {
    pub lower: u32,
    pub upper: u32,
}

type CaseRun = (u32, u32, u32, i32);

struct KeysymTables {
    legacy_lower: Vec<CaseRun>,
    legacy_upper: Vec<CaseRun>,
    keysym_to_unicode: Vec<(u16, u16)>,
    unicode_to_keysym: Vec<(u16, u16)>,
    keyval_names: Vec<(u32, &'static str)>,
    unicode_simple_upper: Vec<CaseRun>,
    unicode_simple_lower: Vec<CaseRun>,
    space_ranges: Vec<(u32, u32)>,
    graphic_ranges: Vec<(u32, u32)>,
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap_or(0)
}

fn parse_runs(data: &str) -> Vec<CaseRun> {
    data.split_ascii_whitespace()
        .map(|tok| {
            let (lhs, delta) = tok.split_once(':').unwrap();
            let (rng, stride) = lhs.split_once('/').map_or((lhs, 1), |(r, s)| (r, s.parse().unwrap()));
            let (a, b) = rng.split_once('-').map_or_else(|| (hex(rng), hex(rng)), |(x, y)| (hex(x), hex(y)));
            (a, b, stride, delta.parse().unwrap())
        })
        .collect()
}

fn parse_ranges(data: &str) -> Vec<(u32, u32)> {
    data.split_ascii_whitespace()
        .map(|tok| tok.split_once('-').map_or_else(|| { let v = hex(tok); (v, v) }, |(a, b)| (hex(a), hex(b))))
        .collect()
}

fn parse_k2u(data: &str) -> Vec<(u16, u16)> {
    let mut out = Vec::new();
    let mut prev = 0u16;
    for tok in data.split_ascii_whitespace() {
        if let Some(rest) = tok.strip_prefix('+') {
            prev += 1;
            out.push((prev, hex(rest) as u16));
        } else {
            let (lhs, rhs) = tok.split_once('=').unwrap();
            if let Some((a, b)) = lhs.split_once('-') {
                let (first, last, base) = (hex(a) as u16, hex(b) as u16, hex(rhs) as u16);
                for off in 0..=(last - first) {
                    out.push((first + off, base + off));
                }
                prev = last;
            } else {
                prev = hex(lhs) as u16;
                out.push((prev, hex(rhs) as u16));
            }
        }
    }
    out
}

fn parse_names(data: &'static str) -> Vec<(u32, &'static str)> {
    let mut out = Vec::new();
    let mut prev = 0u32;
    for tok in data.split_ascii_whitespace() {
        if let Some(name) = tok.strip_prefix('=') {
            out.push((prev, name));
        } else if let Some(name) = tok.strip_prefix('+') {
            prev += 1;
            out.push((prev, name));
        } else {
            let (h, name) = tok.split_once(':').unwrap();
            prev = hex(h);
            out.push((prev, name));
        }
    }
    out
}

fn tables() -> &'static KeysymTables {
    static TABLES: OnceLock<KeysymTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let keysym_to_unicode = parse_k2u(KEYSYM_TO_UNICODE_DATA);
        let mut by_unicode: std::collections::BTreeMap<u16, u16> = std::collections::BTreeMap::new();
        for &(ks, uc) in &keysym_to_unicode {
            if uc >= 0x80 && !matches!(uc, 0x0490 | 0x0491 | 0x0e3e) {
                by_unicode.entry(uc).or_insert(ks);
            }
        }
        for &(ks, uc) in &[(0x09f8, 0x2502), (0x0abd, 0x002e), (0x0ba3, 0x003c), (0x0ba6, 0x003e), (0x0bc3, 0x2229), (0x0bc6, 0x005f), (0x0bcf, 0x25cb), (0x20a9, 0x20a9)] {
            by_unicode.insert(uc, ks);
        }
        let unicode_to_keysym = by_unicode.into_iter().map(|(uc, ks)| (ks, uc)).collect();
        KeysymTables {
            legacy_lower: parse_runs(LEGACY_LOWER_DATA),
            legacy_upper: parse_runs(LEGACY_UPPER_DATA),
            keysym_to_unicode,
            unicode_to_keysym,
            keyval_names: parse_names(KEYVAL_NAMES_DATA),
            unicode_simple_upper: parse_runs(UNICODE_SIMPLE_UPPER_DATA),
            unicode_simple_lower: parse_runs(UNICODE_SIMPLE_LOWER_DATA),
            space_ranges: parse_ranges(UNICODE_SPACE_SEPARATOR_RANGES_DATA),
            graphic_ranges: parse_ranges(UNICODE_GRAPHIC_RANGES_DATA),
        }
    })
}

pub fn keyval_name(keyval: u32) -> Option<String> {
    if is_unicode_keyval(keyval) {
        return Some(format!("U+{:04X}", keyval & UNICODE_SCALAR_MASK));
    }
    let names = &tables().keyval_names;
    let first = names.partition_point(|(value, _)| *value < keyval);
    match names.get(first) {
        Some((value, name)) if *value == keyval => Some((*name).to_owned()),
        _ => (keyval != 0).then(|| format!("{keyval:#x}")),
    }
}

pub fn keyval_from_name(name: &str) -> u32 {
    let name = name.strip_prefix("XF86").unwrap_or(name);
    tables()
        .keyval_names
        .iter()
        .find(|(_, candidate)| *candidate == name)
        .map_or(KEYVAL_VOID_SYMBOL, |(value, _)| *value)
}

pub fn unicode_to_keyval(character: char) -> u32 {
    let scalar = character as u32;
    if latin_one(scalar) {
        return scalar;
    }
    let u2k = &tables().unicode_to_keysym;
    u2k.binary_search_by_key(&scalar, |(_, unicode)| u32::from(*unicode))
        .map_or(scalar | UNICODE_KEYVAL_PREFIX, |i| u32::from(u2k[i].0))
}

pub fn keyval_to_unicode(keyval: u32) -> Option<char> {
    let scalar = if latin_one(keyval) {
        keyval
    } else if is_unicode_keyval(keyval) {
        keyval & UNICODE_SCALAR_MASK
    } else {
        let k2u = &tables().keysym_to_unicode;
        let index = k2u.binary_search_by_key(&keyval, |(ks, _)| u32::from(*ks)).ok()?;
        u32::from(k2u[index].1)
    };
    char::from_u32(scalar)
}

pub fn lower_keyval(keyval: u32) -> u32 {
    let t = tables();
    convert_case(keyval, &t.legacy_lower, &t.unicode_simple_lower)
}

pub(crate) fn upper_keyval(keyval: u32) -> u32 {
    let t = tables();
    convert_case(keyval, &t.legacy_upper, &t.unicode_simple_upper)
}

pub fn keyval_case(keyval: u32) -> KeyvalCase {
    KeyvalCase { lower: lower_keyval(keyval), upper: upper_keyval(keyval) }
}

pub(crate) fn unicode_is_graphic(character: char) -> bool {
    in_ranges(&tables().graphic_ranges, character)
}

pub(crate) fn unicode_is_printable(character: char) -> bool {
    unicode_is_graphic(character) || in_ranges(&tables().space_ranges, character)
}

pub(crate) fn unicode_simple_upper(character: char) -> char {
    let upper = upper_keyval(character as u32 | UNICODE_KEYVAL_PREFIX);
    keyval_to_unicode(upper).unwrap_or(character)
}

fn is_unicode_keyval(keyval: u32) -> bool {
    keyval & UNICODE_KEYVAL_MASK == UNICODE_KEYVAL_PREFIX
}

fn latin_one(value: u32) -> bool {
    (0x20..=0x7e).contains(&value) || (0xa0..=0xff).contains(&value)
}

fn in_ranges(ranges: &[(u32, u32)], character: char) -> bool {
    let value = character as u32;
    let index = ranges.partition_point(|(_, end)| *end < value);
    ranges.get(index).is_some_and(|(start, _)| *start <= value)
}

fn map_case(runs: &[CaseRun], value: u32) -> u32 {
    let index = runs.partition_point(|run| run.1 < value);
    match runs.get(index) {
        Some(&(first, _, stride, delta)) if first <= value && (value - first) % stride == 0 => {
            value.wrapping_add_signed(delta)
        }
        _ => value,
    }
}

fn convert_case(keyval: u32, legacy: &[CaseRun], unicode: &[CaseRun]) -> u32 {
    if !is_unicode_keyval(keyval) {
        return map_case(legacy, keyval);
    }
    char::from_u32(keyval & UNICODE_SCALAR_MASK)
        .and_then(|scalar| char::from_u32(map_case(unicode, scalar as u32)))
        .map_or(keyval, unicode_to_keyval)
}

#[rustfmt::skip]
const LEGACY_LOWER_DATA: &str = concat!(
    "41-5A:32 C0-D6:32 D8-DE:32 1A1:16 1A3-1A6:16 1A9-1AC:16 1AE-1AF:16 1C0-1DE:32 2A1-2A6:16 2AB-2AC:16 2C5-2DE:32 3A3-3AC:16 3BD:2 3C0-3DE:32 6B1-6BF:-16 6E0-6FF:-32 7A1-7AB:16 7C1-7D9:32",
);

#[rustfmt::skip]
const LEGACY_UPPER_DATA: &str = concat!(
    "61-7A:-32 E0-F6:-32 F8-FE:-32 1B1:-16 1B3-1B6:-16 1B9-1BC:-16 1BE-1BF:-16 1E0-1FE:-32 2B1-2B6:-16 2BB-2BC:-16 2E5-2FE:-32 3B3-3BC:-16 3BF:-2 3E0-3FE:-32 6A1-6AF:16 6C0-6DF:32 7B1-7B5:-16 7B7-7B9:-16 7",
    "BB:-16 7E1-7F2:-32 7F4-7F9:-32",
);

#[rustfmt::skip]
const KEYSYM_TO_UNICODE_DATA: &str = concat!(
    "1a1=104 +2d8 +141 1a5=13d +15a 1a9=160 +15e +164 +179 1ae=17d +17b 1b1=105 +2db +142 1b5=13e +15b +2c7 1b9=161 +15f +165 +17a +2dd +17e +17c +154 1c3=102 1c5=139 +106 1c8=10c 1ca=118 1cc=11a 1cf=10e +",
    "110 +143 +147 1d5=150 1d8=158 +16e 1db=170 1de=162 1e0=155 1e3=103 1e5=13a +107 1e8=10d 1ea=119 1ec=11b 1ef=10f +111 +144 +148 1f5=151 1f8=159 +16f 1fb=171 1fe=163 +2d9 2a1=126 2a6=124 2a9=130 2ab=11e",
    " +134 2b1=127 2b6=125 2b9=131 2bb=11f +135 2c5=10a +108 2d5=120 2d8=11c 2dd=16c +15c 2e5=10b +109 2f5=121 2f8=11d 2fd=16d +15d 3a2=138 +156 3a5=128 +13b 3aa=112 +122 +166 3b3=157 3b5=129 +13c 3ba=113 ",
    "+123 +167 +14a 3bf=14b +100 3c7=12e 3cc=116 3cf=12a 3d1=145 +14c +136 3d9=172 3dd=168 +16a 3e0=101 3e7=12f 3ec=117 3ef=12b 3f1=146 +14d +137 3f9=173 3fd=169 +16b 47e=203e 4a1=3002 +300c +300d +3001 +3",
    "0fb +30f2 +30a1 +30a3 +30a5 +30a7 +30a9 +30e3 +30e5 +30e7 +30c3 +30fc +30a2 +30a4 +30a6 +30a8 +30aa +30ab +30ad +30af +30b1 +30b3 +30b5 +30b7 +30b9 +30bb +30bd +30bf +30c1 +30c4 +30c6 +30c8 4c5-4ca=30",
    "ca +30d2 +30d5 +30d8 +30db 4cf-4d3=30de +30e4 +30e6 4d6-4db=30e8 +30ef +30f3 +309b +309c 5ac=60c 5bb=61b 5bf=61f 5c1-5da=621 5e0-5f2=640 6a1=452 +453 +451 6a4-6ac=454 +491 +45e +45f +2116 +402 +403 +4",
    "01 6b4-6bc=404 +490 +40e +40f +44e +430 +431 +446 +434 +435 +444 +433 +445 6c9-6d0=438 +44f 6d2-6d5=440 +436 +432 +44c +44b +437 +448 +44d +449 +447 +44a +42e +410 +411 +426 +414 +415 +424 +413 +425 6",
    "e9-6f0=418 +42f 6f2-6f5=420 +416 +412 +42c +42b +417 +428 +42d +429 +427 +42a 7a1=386 7a2-7a4=388 +3aa 7a7=38c +38e +3ab 7ab=38f 7ae=385 +2015 7b1-7b4=3ac +3ca +390 +3cc +3cd +3cb +3b0 +3ce 7c1-7d1=39",
    "1 +3a3 7d4-7d9=3a4 7e1-7f1=3b1 +3c3 +3c2 7f4-7f9=3c4 8a4=2320 +2321 +2502 8bc=2264 +2260 +2265 +222b +2234 +221d +221e 8c5=2207 8c8=2245 8cd=21d4 +21d2 +2261 8d6=221a 8da=2282 +2283 +2229 +222a +2227 ",
    "+2228 8ef=2202 8f6=192 8fb-8fe=2190 9df=2422 +25c6 +2592 +2409 +240c +240d +240a 9e8=2424 +240b +2518 +2510 +250c +2514 +253c 9f1=2500 9f4=251c +2524 +2534 +252c +2502 aa1=2003 +2002 +2004 +2005 aa5-a",
    "a8=2007 +2014 +2013 aae=2026 ab0-ab7=2153 +2105 abb=2012 +2329 +2e +232a ac3-ac6=215b ac9=2122 +2613 acc=25c1 +25b7 +25cb +25a1 +2018 +2019 +201c +201d +211e ad6=2032 +2033 ad9=271d adb=25ac +25c0 +25",
    "b6 +25cf +25a0 +25e6 +25ab +25ad +25b3 +25bd +2606 +2022 +25aa +25b2 +25bc +261c +261e +2663 +2666 +2665 af0=2720 +2020 +2021 +2713 +2717 +266f +266d +2642 +2640 +260e +2315 +2117 +2038 +201a +201e ba",
    "3=3c ba6=3e ba8=2228 +2227 bc0=af bc2=22a4 +2229 +230a bc6=5f bca=2218 bcc=2395 bce=22a5 +25cb bd3=2308 bd6=222a bd8=2283 bda=2282 bdc=22a3 bfc=22a2 cdf=2017 ce0-cfa=5d0 da1-dda=e01 dde-ded=e3e df0-df",
    "9=e50 ea1-ed3=3131 ed4-eee=11a8 +316d +3171 +3178 +317f ef4=3184 +3186 +318d +318e +11eb efa=11f9 eff=20a9 13bc=152 +153 +178 20a0-20ac=20a0 ff08-ff0b=8 ff0d=d ff1b=1b ff80=20 ffaa-ffb9=2a ffbd=3d fff",
    "f=7f",
);

#[rustfmt::skip]
const KEYVAL_NAMES_DATA: &str = concat!(
    "20:space +exclam +quotedbl +numbersign +dollar +percent +ampersand +apostrophe =quoteright +parenleft +parenright +asterisk +plus +comma +minus +period +slash +0 +1 +2 +3 +4 +5 +6 +7 +8 +9 +colon +sem",
    "icolon +less +equal +greater +question +at +A +B +C +D +E +F +G +H +I +J +K +L +M +N +O +P +Q +R +S +T +U +V +W +X +Y +Z +bracketleft +backslash +bracketright +asciicircum +underscore +grave =quotelef",
    "t +a +b +c +d +e +f +g +h +i +j +k +l +m +n +o +p +q +r +s +t +u +v +w +x +y +z +braceleft +bar +braceright +asciitilde a0:nobreakspace +exclamdown +cent +sterling +currency +yen +brokenbar +section +",
    "diaeresis +copyright +ordfeminine +guillemotleft +notsign +hyphen +registered +macron +degree +plusminus +twosuperior +threesuperior +acute +mu +paragraph +periodcentered +cedilla +onesuperior +mascul",
    "ine +guillemotright +onequarter +onehalf +threequarters +questiondown +Agrave +Aacute +Acircumflex +Atilde +Adiaeresis +Aring +AE +Ccedilla +Egrave +Eacute +Ecircumflex +Ediaeresis +Igrave +Iacute +Ic",
    "ircumflex +Idiaeresis +Eth =ETH +Ntilde +Ograve +Oacute +Ocircumflex +Otilde +Odiaeresis +multiply +Ooblique =Oslash +Ugrave +Uacute +Ucircumflex +Udiaeresis +Yacute +Thorn =THORN +ssharp +agrave +aac",
    "ute +acircumflex +atilde +adiaeresis +aring +ae +ccedilla +egrave +eacute +ecircumflex +ediaeresis +igrave +iacute +icircumflex +idiaeresis +eth +ntilde +ograve +oacute +ocircumflex +otilde +odiaeresi",
    "s +division +ooblique =oslash +ugrave +uacute +ucircumflex +udiaeresis +yacute +thorn +ydiaeresis 1a1:Aogonek +breve +Lstroke 1a5:Lcaron +Sacute 1a9:Scaron +Scedilla +Tcaron +Zacute 1ae:Zcaron +Zabove",
    "dot 1b1:aogonek +ogonek +lstroke 1b5:lcaron +sacute +caron 1b9:scaron +scedilla +tcaron +zacute +doubleacute +zcaron +zabovedot +Racute 1c3:Abreve 1c5:Lacute +Cacute 1c8:Ccaron 1ca:Eogonek 1cc:Ecaron ",
    "1cf:Dcaron +Dstroke +Nacute +Ncaron 1d5:Odoubleacute 1d8:Rcaron +Uring 1db:Udoubleacute 1de:Tcedilla 1e0:racute 1e3:abreve 1e5:lacute +cacute 1e8:ccaron 1ea:eogonek 1ec:ecaron 1ef:dcaron +dstroke +nac",
    "ute +ncaron 1f5:odoubleacute 1f8:rcaron +uring 1fb:udoubleacute 1fe:tcedilla +abovedot 2a1:Hstroke 2a6:Hcircumflex 2a9:Iabovedot 2ab:Gbreve +Jcircumflex 2b1:hstroke 2b6:hcircumflex 2b9:idotless 2bb:gb",
    "reve +jcircumflex 2c5:Cabovedot +Ccircumflex 2d5:Gabovedot 2d8:Gcircumflex 2dd:Ubreve +Scircumflex 2e5:cabovedot +ccircumflex 2f5:gabovedot 2f8:gcircumflex 2fd:ubreve +scircumflex 3a2:kappa =kra +Rced",
    "illa 3a5:Itilde +Lcedilla 3aa:Emacron +Gcedilla +Tslash 3b3:rcedilla 3b5:itilde +lcedilla 3ba:emacron +gcedilla +tslash +ENG 3bf:eng +Amacron 3c7:Iogonek 3cc:Eabovedot 3cf:Imacron 3d1:Ncedilla +Omacro",
    "n +Kcedilla 3d9:Uogonek 3dd:Utilde +Umacron 3e0:amacron 3e7:iogonek 3ec:eabovedot 3ef:imacron 3f1:ncedilla +omacron +kcedilla 3f9:uogonek 3fd:utilde +umacron 47e:overline 4a1:kana_fullstop +kana_openi",
    "ngbracket +kana_closingbracket +kana_comma +kana_conjunctive =kana_middledot +kana_WO +kana_a +kana_i +kana_u +kana_e +kana_o +kana_ya +kana_yu +kana_yo +kana_tsu =kana_tu +prolongedsound +kana_A +kan",
    "a_I +kana_U +kana_E +kana_O +kana_KA +kana_KI +kana_KU +kana_KE +kana_KO +kana_SA +kana_SHI +kana_SU +kana_SE +kana_SO +kana_TA +kana_CHI =kana_TI +kana_TSU =kana_TU +kana_TE +kana_TO +kana_NA +kana_N",
    "I +kana_NU +kana_NE +kana_NO +kana_HA +kana_HI +kana_FU =kana_HU +kana_HE +kana_HO +kana_MA +kana_MI +kana_MU +kana_ME +kana_MO +kana_YA +kana_YU +kana_YO +kana_RA +kana_RI +kana_RU +kana_RE +kana_RO ",
    "+kana_WA +kana_N +voicedsound +semivoicedsound 5ac:Arabic_comma 5bb:Arabic_semicolon 5bf:Arabic_question_mark 5c1:Arabic_hamza +Arabic_maddaonalef +Arabic_hamzaonalef +Arabic_hamzaonwaw +Arabic_hamzau",
    "nderalef +Arabic_hamzaonyeh +Arabic_alef +Arabic_beh +Arabic_tehmarbuta +Arabic_teh +Arabic_theh +Arabic_jeem +Arabic_hah +Arabic_khah +Arabic_dal +Arabic_thal +Arabic_ra +Arabic_zain +Arabic_seen +Ar",
    "abic_sheen +Arabic_sad +Arabic_dad +Arabic_tah +Arabic_zah +Arabic_ain +Arabic_ghain 5e0:Arabic_tatweel +Arabic_feh +Arabic_qaf +Arabic_kaf +Arabic_lam +Arabic_meem +Arabic_noon +Arabic_ha =Arabic_heh",
    " +Arabic_waw +Arabic_alefmaksura +Arabic_yeh +Arabic_fathatan +Arabic_dammatan +Arabic_kasratan +Arabic_fatha +Arabic_damma +Arabic_kasra +Arabic_shadda +Arabic_sukun 6a1:Serbian_dje +Macedonia_gje +C",
    "yrillic_io +Ukrainian_ie =Ukranian_je +Macedonia_dse +Ukrainian_i =Ukranian_i +Ukrainian_yi =Ukranian_yi +Cyrillic_je =Serbian_je +Cyrillic_lje =Serbian_lje +Cyrillic_nje =Serbian_nje +Serbian_tshe +M",
    "acedonia_kje +Ukrainian_ghe_with_upturn +Byelorussian_shortu +Cyrillic_dzhe =Serbian_dze +numerosign +Serbian_DJE +Macedonia_GJE +Cyrillic_IO +Ukrainian_IE =Ukranian_JE +Macedonia_DSE +Ukrainian_I =Uk",
    "ranian_I +Ukrainian_YI =Ukranian_YI +Cyrillic_JE =Serbian_JE +Cyrillic_LJE =Serbian_LJE +Cyrillic_NJE =Serbian_NJE +Serbian_TSHE +Macedonia_KJE +Ukrainian_GHE_WITH_UPTURN +Byelorussian_SHORTU +Cyrilli",
    "c_DZHE =Serbian_DZE +Cyrillic_yu +Cyrillic_a +Cyrillic_be +Cyrillic_tse +Cyrillic_de +Cyrillic_ie +Cyrillic_ef +Cyrillic_ghe +Cyrillic_ha +Cyrillic_i +Cyrillic_shorti +Cyrillic_ka +Cyrillic_el +Cyrill",
    "ic_em +Cyrillic_en +Cyrillic_o +Cyrillic_pe +Cyrillic_ya +Cyrillic_er +Cyrillic_es +Cyrillic_te +Cyrillic_u +Cyrillic_zhe +Cyrillic_ve +Cyrillic_softsign +Cyrillic_yeru +Cyrillic_ze +Cyrillic_sha +Cyr",
    "illic_e +Cyrillic_shcha +Cyrillic_che +Cyrillic_hardsign +Cyrillic_YU +Cyrillic_A +Cyrillic_BE +Cyrillic_TSE +Cyrillic_DE +Cyrillic_IE +Cyrillic_EF +Cyrillic_GHE +Cyrillic_HA +Cyrillic_I +Cyrillic_SHO",
    "RTI +Cyrillic_KA +Cyrillic_EL +Cyrillic_EM +Cyrillic_EN +Cyrillic_O +Cyrillic_PE +Cyrillic_YA +Cyrillic_ER +Cyrillic_ES +Cyrillic_TE +Cyrillic_U +Cyrillic_ZHE +Cyrillic_VE +Cyrillic_SOFTSIGN +Cyrillic",
    "_YERU +Cyrillic_ZE +Cyrillic_SHA +Cyrillic_E +Cyrillic_SHCHA +Cyrillic_CHE +Cyrillic_HARDSIGN 7a1:Greek_ALPHAaccent +Greek_EPSILONaccent +Greek_ETAaccent +Greek_IOTAaccent +Greek_IOTAdiaeresis =Greek_",
    "IOTAdieresis 7a7:Greek_OMICRONaccent +Greek_UPSILONaccent +Greek_UPSILONdieresis 7ab:Greek_OMEGAaccent 7ae:Greek_accentdieresis +Greek_horizbar 7b1:Greek_alphaaccent +Greek_epsilonaccent +Greek_etaacc",
    "ent +Greek_iotaaccent +Greek_iotadieresis +Greek_iotaaccentdieresis +Greek_omicronaccent +Greek_upsilonaccent +Greek_upsilondieresis +Greek_upsilonaccentdieresis +Greek_omegaaccent 7c1:Greek_ALPHA +Gr",
    "eek_BETA +Greek_GAMMA +Greek_DELTA +Greek_EPSILON +Greek_ZETA +Greek_ETA +Greek_THETA +Greek_IOTA +Greek_KAPPA +Greek_LAMBDA =Greek_LAMDA +Greek_MU +Greek_NU +Greek_XI +Greek_OMICRON +Greek_PI +Greek_",
    "RHO +Greek_SIGMA 7d4:Greek_TAU +Greek_UPSILON +Greek_PHI +Greek_CHI +Greek_PSI +Greek_OMEGA 7e1:Greek_alpha +Greek_beta +Greek_gamma +Greek_delta +Greek_epsilon +Greek_zeta +Greek_eta +Greek_theta +Gr",
    "eek_iota +Greek_kappa +Greek_lambda =Greek_lamda +Greek_mu +Greek_nu +Greek_xi +Greek_omicron +Greek_pi +Greek_rho +Greek_sigma +Greek_finalsmallsigma +Greek_tau +Greek_upsilon +Greek_phi +Greek_chi +",
    "Greek_psi +Greek_omega 8a1:leftradical +topleftradical +horizconnector +topintegral +botintegral +vertconnector +topleftsqbracket +botleftsqbracket +toprightsqbracket +botrightsqbracket +topleftparens",
    " +botleftparens +toprightparens +botrightparens +leftmiddlecurlybrace +rightmiddlecurlybrace +topleftsummation +botleftsummation +topvertsummationconnector +botvertsummationconnector +toprightsummatio",
    "n +botrightsummation +rightmiddlesummation 8bc:lessthanequal +notequal +greaterthanequal +integral +therefore +variation +infinity 8c5:nabla 8c8:approximate +similarequal 8cd:ifonlyif +implies +identi",
    "cal 8d6:radical 8da:includedin +includes +intersection +union +logicaland +logicalor 8ef:partialderivative 8f6:function 8fb:leftarrow +uparrow +rightarrow +downarrow 9df:blank +soliddiamond +checkerbo",
    "ard +ht +ff +cr +lf 9e8:nl +vt +lowrightcorner +uprightcorner +upleftcorner +lowleftcorner +crossinglines +horizlinescan1 +horizlinescan3 +horizlinescan5 +horizlinescan7 +horizlinescan9 +leftt +rightt",
    " +bott +topt +vertbar aa1:emspace +enspace +em3space +em4space +digitspace +punctspace +thinspace +hairspace +emdash +endash aac:signifblank aae:ellipsis +doubbaselinedot +onethird +twothirds +onefift",
    "h +twofifths +threefifths +fourfifths +onesixth +fivesixths +careof abb:figdash +leftanglebracket +decimalpoint +rightanglebracket +marker ac3:oneeighth +threeeighths +fiveeighths +seveneighths ac9:tr",
    "ademark +signaturemark +trademarkincircle +leftopentriangle +rightopentriangle +emopencircle +emopenrectangle +leftsinglequotemark +rightsinglequotemark +leftdoublequotemark +rightdoublequotemark +pre",
    "scription +permille +minutes +seconds ad9:latincross +hexagram +filledrectbullet +filledlefttribullet +filledrighttribullet +emfilledcircle +emfilledrect +enopencircbullet +enopensquarebullet +openrec",
    "tbullet +opentribulletup +opentribulletdown +openstar +enfilledcircbullet +enfilledsqbullet +filledtribulletup +filledtribulletdown +leftpointer +rightpointer +club +diamond +heart af0:maltesecross +d",
    "agger +doubledagger +checkmark +ballotcross +musicalsharp +musicalflat +malesymbol +femalesymbol +telephone +telephonerecorder +phonographcopyright +caret +singlelowquotemark +doublelowquotemark +curs",
    "or ba3:leftcaret ba6:rightcaret ba8:downcaret +upcaret bc0:overbar bc2:downtack +upshoe +downstile bc6:underbar bca:jot bcc:quad bce:uptack +circle bd3:upstile bd6:downshoe bd8:rightshoe bda:leftshoe ",
    "bdc:lefttack bfc:righttack cdf:hebrew_doublelowline +hebrew_aleph +hebrew_bet =hebrew_beth +hebrew_gimel =hebrew_gimmel +hebrew_dalet =hebrew_daleth +hebrew_he +hebrew_waw +hebrew_zain =hebrew_zayin +",
    "hebrew_chet =hebrew_het +hebrew_tet =hebrew_teth +hebrew_yod +hebrew_finalkaph +hebrew_kaph +hebrew_lamed +hebrew_finalmem +hebrew_mem +hebrew_finalnun +hebrew_nun +hebrew_samech =hebrew_samekh +hebre",
    "w_ayin +hebrew_finalpe +hebrew_pe +hebrew_finalzade =hebrew_finalzadi +hebrew_zade =hebrew_zadi +hebrew_kuf =hebrew_qoph +hebrew_resh +hebrew_shin +hebrew_taf =hebrew_taw da1:Thai_kokai +Thai_khokhai ",
    "+Thai_khokhuat +Thai_khokhwai +Thai_khokhon +Thai_khorakhang +Thai_ngongu +Thai_chochan +Thai_choching +Thai_chochang +Thai_soso +Thai_chochoe +Thai_yoying +Thai_dochada +Thai_topatak +Thai_thothan +T",
    "hai_thonangmontho +Thai_thophuthao +Thai_nonen +Thai_dodek +Thai_totao +Thai_thothung +Thai_thothahan +Thai_thothong +Thai_nonu +Thai_bobaimai +Thai_popla +Thai_phophung +Thai_fofa +Thai_phophan +Thai",
    "_fofan +Thai_phosamphao +Thai_moma +Thai_yoyak +Thai_rorua +Thai_ru +Thai_loling +Thai_lu +Thai_wowaen +Thai_sosala +Thai_sorusi +Thai_sosua +Thai_hohip +Thai_lochula +Thai_oang +Thai_honokhuk +Thai_p",
    "aiyannoi +Thai_saraa +Thai_maihanakat +Thai_saraaa +Thai_saraam +Thai_sarai +Thai_saraii +Thai_saraue +Thai_sarauee +Thai_sarau +Thai_sarauu +Thai_phinthu dde:Thai_maihanakat_maitho +Thai_baht +Thai_s",
    "arae +Thai_saraae +Thai_sarao +Thai_saraaimaimuan +Thai_saraaimaimalai +Thai_lakkhangyao +Thai_maiyamok +Thai_maitaikhu +Thai_maiek +Thai_maitho +Thai_maitri +Thai_maichattawa +Thai_thanthakhat +Thai_",
    "nikhahit df0:Thai_leksun +Thai_leknung +Thai_leksong +Thai_leksam +Thai_leksi +Thai_lekha +Thai_lekhok +Thai_lekchet +Thai_lekpaet +Thai_lekkao ea1:Hangul_Kiyeog +Hangul_SsangKiyeog +Hangul_KiyeogSios",
    " +Hangul_Nieun +Hangul_NieunJieuj +Hangul_NieunHieuh +Hangul_Dikeud +Hangul_SsangDikeud +Hangul_Rieul +Hangul_RieulKiyeog +Hangul_RieulMieum +Hangul_RieulPieub +Hangul_RieulSios +Hangul_RieulTieut +Ha",
    "ngul_RieulPhieuf +Hangul_RieulHieuh +Hangul_Mieum +Hangul_Pieub +Hangul_SsangPieub +Hangul_PieubSios +Hangul_Sios +Hangul_SsangSios +Hangul_Ieung +Hangul_Jieuj +Hangul_SsangJieuj +Hangul_Cieuc +Hangul",
    "_Khieuq +Hangul_Tieut +Hangul_Phieuf +Hangul_Hieuh +Hangul_A +Hangul_AE +Hangul_YA +Hangul_YAE +Hangul_EO +Hangul_E +Hangul_YEO +Hangul_YE +Hangul_O +Hangul_WA +Hangul_WAE +Hangul_OE +Hangul_YO +Hangu",
    "l_U +Hangul_WEO +Hangul_WE +Hangul_WI +Hangul_YU +Hangul_EU +Hangul_YI +Hangul_I +Hangul_J_Kiyeog +Hangul_J_SsangKiyeog +Hangul_J_KiyeogSios +Hangul_J_Nieun +Hangul_J_NieunJieuj +Hangul_J_NieunHieuh +",
    "Hangul_J_Dikeud +Hangul_J_Rieul +Hangul_J_RieulKiyeog +Hangul_J_RieulMieum +Hangul_J_RieulPieub +Hangul_J_RieulSios +Hangul_J_RieulTieut +Hangul_J_RieulPhieuf +Hangul_J_RieulHieuh +Hangul_J_Mieum +Han",
    "gul_J_Pieub +Hangul_J_PieubSios +Hangul_J_Sios +Hangul_J_SsangSios +Hangul_J_Ieung +Hangul_J_Jieuj +Hangul_J_Cieuc +Hangul_J_Khieuq +Hangul_J_Tieut +Hangul_J_Phieuf +Hangul_J_Hieuh +Hangul_RieulYeorin",
    "Hieuh +Hangul_SunkyeongeumMieum +Hangul_SunkyeongeumPieub +Hangul_PanSios +Hangul_KkogjiDalrinIeung +Hangul_SunkyeongeumPhieuf +Hangul_YeorinHieuh +Hangul_AraeA +Hangul_AraeAE +Hangul_J_PanSios +Hangu",
    "l_J_KkogjiDalrinIeung +Hangul_J_YeorinHieuh eff:Korean_Won 13bc:OE +oe +Ydiaeresis 20ac:EuroSign fd01:3270_Duplicate +3270_FieldMark +3270_Right2 +3270_Left2 +3270_BackTab +3270_EraseEOF +3270_EraseIn",
    "put +3270_Reset +3270_Quit +3270_PA1 +3270_PA2 +3270_PA3 +3270_Test +3270_Attn +3270_CursorBlink +3270_AltCursor +3270_KeyClick +3270_Jump +3270_Ident +3270_Rule +3270_Copy +3270_Play +3270_Setup +327",
    "0_Record +3270_ChangeScreen +3270_DeleteWord +3270_ExSelect +3270_CursorSelect +3270_PrintScreen +3270_Enter fe01:ISO_Lock +ISO_Level2_Latch +ISO_Level3_Shift +ISO_Level3_Latch +ISO_Level3_Lock +ISO_G",
    "roup_Latch +ISO_Group_Lock +ISO_Next_Group +ISO_Next_Group_Lock +ISO_Prev_Group +ISO_Prev_Group_Lock +ISO_First_Group +ISO_First_Group_Lock +ISO_Last_Group +ISO_Last_Group_Lock fe11:ISO_Level5_Shift +",
    "ISO_Level5_Latch +ISO_Level5_Lock fe20:ISO_Left_Tab +ISO_Move_Line_Up +ISO_Move_Line_Down +ISO_Partial_Line_Up +ISO_Partial_Line_Down +ISO_Partial_Space_Left +ISO_Partial_Space_Right +ISO_Set_Margin_L",
    "eft +ISO_Set_Margin_Right +ISO_Release_Margin_Left +ISO_Release_Margin_Right +ISO_Release_Both_Margins +ISO_Fast_Cursor_Left +ISO_Fast_Cursor_Right +ISO_Fast_Cursor_Up +ISO_Fast_Cursor_Down +ISO_Conti",
    "nuous_Underline +ISO_Discontinuous_Underline +ISO_Emphasize +ISO_Center_Object +ISO_Enter fe50:dead_grave +dead_acute +dead_circumflex +dead_perispomeni =dead_tilde +dead_macron +dead_breve +dead_abov",
    "edot +dead_diaeresis +dead_abovering +dead_doubleacute +dead_caron +dead_cedilla +dead_ogonek +dead_iota +dead_voiced_sound +dead_semivoiced_sound +dead_belowdot +dead_hook +dead_horn +dead_stroke +de",
    "ad_abovecomma =dead_psili +dead_abovereversedcomma =dead_dasia +dead_doublegrave +dead_belowring +dead_belowmacron +dead_belowcircumflex +dead_belowtilde +dead_belowbreve +dead_belowdiaeresis +dead_in",
    "vertedbreve +dead_belowcomma +dead_currency +AccessX_Enable +AccessX_Feedback_Enable +RepeatKeys_Enable +SlowKeys_Enable +BounceKeys_Enable +StickyKeys_Enable +MouseKeys_Enable +MouseKeys_Accel_Enable",
    " +Overlay1_Enable +Overlay2_Enable +AudibleBell_Enable fe80:dead_a +dead_A +dead_e +dead_E +dead_i +dead_I +dead_o +dead_O +dead_u +dead_U +dead_small_schwa +dead_capital_schwa +dead_greek fea0:ch +Ch",
    " +CH +c_h +C_h +C_H fed0:First_Virtual_Screen +Prev_Virtual_Screen +Next_Virtual_Screen fed4:Last_Virtual_Screen +Terminate_Server fee0:Pointer_Left +Pointer_Right +Pointer_Up +Pointer_Down +Pointer_U",
    "pLeft +Pointer_UpRight +Pointer_DownLeft +Pointer_DownRight +Pointer_Button_Dflt +Pointer_Button1 +Pointer_Button2 +Pointer_Button3 +Pointer_Button4 +Pointer_Button5 +Pointer_DblClick_Dflt +Pointer_Db",
    "lClick1 +Pointer_DblClick2 +Pointer_DblClick3 +Pointer_DblClick4 +Pointer_DblClick5 +Pointer_Drag_Dflt +Pointer_Drag1 +Pointer_Drag2 +Pointer_Drag3 +Pointer_Drag4 +Pointer_EnableKeys +Pointer_Accelera",
    "te +Pointer_DfltBtnNext +Pointer_DfltBtnPrev +Pointer_Drag5 ff08:BackSpace +Tab +Linefeed +Clear ff0d:Return ff13:Pause +Scroll_Lock +Sys_Req ff1b:Escape ff20:Multi_key +Kanji +Muhenkan +Henkan =Henka",
    "n_Mode +Romaji +Hiragana +Katakana +Hiragana_Katakana +Zenkaku +Hankaku +Zenkaku_Hankaku +Touroku +Massyo +Kana_Lock +Kana_Shift +Eisu_Shift +Eisu_toggle +Hangul +Hangul_Start +Hangul_End +Hangul_Hanj",
    "a +Hangul_Jamo +Hangul_Romaja +Codeinput =Hangul_Codeinput =Kanji_Bangou +Hangul_Jeonja +Hangul_Banja +Hangul_PreHanja +Hangul_PostHanja +Hangul_SingleCandidate =SingleCandidate +Hangul_MultipleCandid",
    "ate =MultipleCandidate =Zen_Koho +Hangul_PreviousCandidate =Mae_Koho =PreviousCandidate +Hangul_Special ff50:Home +Left +Up +Right +Down +Page_Up =Prior +Page_Down =Next +End +Begin ff60:Select +Print",
    " +Execute +Insert ff65:Undo +Redo +Menu +Find +Cancel +Help +Break ff7e:Arabic_switch =Greek_switch =Hangul_switch =Hebrew_switch =ISO_Group_Shift =kana_switch =Mode_switch =script_switch +Num_Lock +K",
    "P_Space ff89:KP_Tab ff8d:KP_Enter ff91:KP_F1 +KP_F2 +KP_F3 +KP_F4 +KP_Home +KP_Left +KP_Up +KP_Right +KP_Down +KP_Page_Up =KP_Prior +KP_Next =KP_Page_Down +KP_End +KP_Begin +KP_Insert +KP_Delete ffaa:",
    "KP_Multiply +KP_Add +KP_Separator +KP_Subtract +KP_Decimal +KP_Divide +KP_0 +KP_1 +KP_2 +KP_3 +KP_4 +KP_5 +KP_6 +KP_7 +KP_8 +KP_9 ffbd:KP_Equal +F1 +F2 +F3 +F4 +F5 +F6 +F7 +F8 +F9 +F10 +F11 =L1 +F12 =",
    "L2 +F13 =L3 +F14 =L4 +F15 =L5 +F16 =L6 +F17 =L7 +F18 =L8 +F19 =L9 +F20 =L10 +F21 =R1 +F22 =R2 +F23 =R3 +F24 =R4 +F25 =R5 +F26 =R6 +F27 =R7 +F28 =R8 +F29 =R9 +F30 =R10 +F31 =R11 +F32 =R12 +F33 =R13 +F3",
    "4 =R14 +F35 =R15 +Shift_L +Shift_R +Control_L +Control_R +Caps_Lock +Shift_Lock +Meta_L +Meta_R +Alt_L +Alt_R +Super_L +Super_R +Hyper_L +Hyper_R fff1:braille_dot_1 +braille_dot_2 +braille_dot_3 +brai",
    "lle_dot_4 +braille_dot_5 +braille_dot_6 +braille_dot_7 +braille_dot_8 +braille_dot_9 +braille_dot_10 ffff:Delete 100012c:Ibreve +ibreve 1000174:Wcircumflex +wcircumflex +Ycircumflex +ycircumflex 10001",
    "8f:SCHWA 100019f:Obarred +Ohorn +ohorn 10001af:Uhorn +uhorn 10001b5:Zstroke +zstroke +EZH 10001d1:Ocaron +ocaron 10001e6:Gcaron +gcaron 1000259:schwa 1000275:obarred 1000292:ezh 1000492:Cyrillic_GHE_b",
    "ar +Cyrillic_ghe_bar 1000496:Cyrillic_ZHE_descender +Cyrillic_zhe_descender 100049a:Cyrillic_KA_descender +Cyrillic_ka_descender +Cyrillic_KA_vertstroke +Cyrillic_ka_vertstroke 10004a2:Cyrillic_EN_des",
    "cender +Cyrillic_en_descender 10004ae:Cyrillic_U_straight +Cyrillic_u_straight +Cyrillic_U_straight_bar +Cyrillic_u_straight_bar +Cyrillic_HA_descender +Cyrillic_ha_descender 10004b6:Cyrillic_CHE_desc",
    "ender +Cyrillic_che_descender +Cyrillic_CHE_vertstroke +Cyrillic_che_vertstroke +Cyrillic_SHHA +Cyrillic_shha 10004d8:Cyrillic_SCHWA +Cyrillic_schwa 10004e2:Cyrillic_I_macron +Cyrillic_i_macron 10004e",
    "8:Cyrillic_O_bar +Cyrillic_o_bar 10004ee:Cyrillic_U_macron +Cyrillic_u_macron 1000531:Armenian_AYB +Armenian_BEN +Armenian_GIM +Armenian_DA +Armenian_YECH +Armenian_ZA +Armenian_E +Armenian_AT +Armeni",
    "an_TO +Armenian_ZHE +Armenian_INI +Armenian_LYUN +Armenian_KHE +Armenian_TSA +Armenian_KEN +Armenian_HO +Armenian_DZA +Armenian_GHAT +Armenian_TCHE +Armenian_MEN +Armenian_HI +Armenian_NU +Armenian_SH",
    "A +Armenian_VO +Armenian_CHA +Armenian_PE +Armenian_JE +Armenian_RA +Armenian_SE +Armenian_VEV +Armenian_TYUN +Armenian_RE +Armenian_TSO +Armenian_VYUN +Armenian_PYUR +Armenian_KE +Armenian_O +Armenia",
    "n_FE 100055a:Armenian_apostrophe +Armenian_accent =Armenian_shesht +Armenian_amanak =Armenian_exclam +Armenian_but =Armenian_separation_mark +Armenian_paruyk =Armenian_question 1000561:Armenian_ayb +A",
    "rmenian_ben +Armenian_gim +Armenian_da +Armenian_yech +Armenian_za +Armenian_e +Armenian_at +Armenian_to +Armenian_zhe +Armenian_ini +Armenian_lyun +Armenian_khe +Armenian_tsa +Armenian_ken +Armenian_",
    "ho +Armenian_dza +Armenian_ghat +Armenian_tche +Armenian_men +Armenian_hi +Armenian_nu +Armenian_sha +Armenian_vo +Armenian_cha +Armenian_pe +Armenian_je +Armenian_ra +Armenian_se +Armenian_vev +Armen",
    "ian_tyun +Armenian_re +Armenian_tso +Armenian_vyun +Armenian_pyur +Armenian_ke +Armenian_o +Armenian_fe +Armenian_ligature_ew 1000589:Armenian_full_stop =Armenian_verjaket +Armenian_hyphen =Armenian_y",
    "entamna 1000653:Arabic_madda_above +Arabic_hamza_above +Arabic_hamza_below 1000660:Arabic_0 +Arabic_1 +Arabic_2 +Arabic_3 +Arabic_4 +Arabic_5 +Arabic_6 +Arabic_7 +Arabic_8 +Arabic_9 +Arabic_percent 10",
    "00670:Arabic_superscript_alef 1000679:Arabic_tteh 100067e:Arabic_peh 1000686:Arabic_tcheh 1000688:Arabic_ddal 1000691:Arabic_rreh 1000698:Arabic_jeh 10006a4:Arabic_veh 10006a9:Arabic_keheh 10006af:Ara",
    "bic_gaf 10006ba:Arabic_noon_ghunna 10006be:Arabic_heh_doachashmee 10006c1:Arabic_heh_goal 10006cc:Arabic_farsi_yeh =Farsi_yeh 10006d2:Arabic_yeh_baree 10006d4:Arabic_fullstop 10006f0:Farsi_0 +Farsi_1 ",
    "+Farsi_2 +Farsi_3 +Farsi_4 +Farsi_5 +Farsi_6 +Farsi_7 +Farsi_8 +Farsi_9 1000d82:Sinh_ng +Sinh_h2 1000d85:Sinh_a +Sinh_aa +Sinh_ae +Sinh_aee +Sinh_i +Sinh_ii +Sinh_u +Sinh_uu +Sinh_ri +Sinh_rii +Sinh_l",
    "u +Sinh_luu +Sinh_e +Sinh_ee +Sinh_ai +Sinh_o +Sinh_oo +Sinh_au 1000d9a:Sinh_ka +Sinh_kha +Sinh_ga +Sinh_gha +Sinh_ng2 +Sinh_nga +Sinh_ca +Sinh_cha +Sinh_ja +Sinh_jha +Sinh_nya +Sinh_jnya +Sinh_nja +S",
    "inh_tta +Sinh_ttha +Sinh_dda +Sinh_ddha +Sinh_nna +Sinh_ndda +Sinh_tha +Sinh_thha +Sinh_dha +Sinh_dhha +Sinh_na 1000db3:Sinh_ndha +Sinh_pa +Sinh_pha +Sinh_ba +Sinh_bha +Sinh_ma +Sinh_mba +Sinh_ya +Sin",
    "h_ra 1000dbd:Sinh_la 1000dc0:Sinh_va +Sinh_sha +Sinh_ssha +Sinh_sa +Sinh_ha +Sinh_lla +Sinh_fa 1000dca:Sinh_al 1000dcf:Sinh_aa2 +Sinh_ae2 +Sinh_aee2 +Sinh_i2 +Sinh_ii2 +Sinh_u2 1000dd6:Sinh_uu2 1000dd",
    "8:Sinh_ru2 +Sinh_e2 +Sinh_ee2 +Sinh_ai2 +Sinh_o2 +Sinh_oo2 +Sinh_au2 +Sinh_lu2 1000df2:Sinh_ruu2 +Sinh_luu2 +Sinh_kunddaliya 10010d0:Georgian_an +Georgian_ban +Georgian_gan +Georgian_don +Georgian_en ",
    "+Georgian_vin +Georgian_zen +Georgian_tan +Georgian_in +Georgian_kan +Georgian_las +Georgian_man +Georgian_nar +Georgian_on +Georgian_par +Georgian_zhar +Georgian_rae +Georgian_san +Georgian_tar +Geor",
    "gian_un +Georgian_phar +Georgian_khar +Georgian_ghan +Georgian_qar +Georgian_shin +Georgian_chin +Georgian_can +Georgian_jil +Georgian_cil +Georgian_char +Georgian_xan +Georgian_jhan +Georgian_hae +Ge",
    "orgian_he +Georgian_hie +Georgian_we +Georgian_har +Georgian_hoe +Georgian_fi 1001e02:Babovedot +babovedot 1001e0a:Dabovedot +dabovedot 1001e1e:Fabovedot +fabovedot 1001e36:Lbelowdot +lbelowdot 1001e4",
    "0:Mabovedot +mabovedot 1001e56:Pabovedot +pabovedot 1001e60:Sabovedot +sabovedot 1001e6a:Tabovedot +tabovedot 1001e80:Wgrave +wgrave +Wacute +wacute +Wdiaeresis +wdiaeresis 1001e8a:Xabovedot +xabovedo",
    "t 1001ea0:Abelowdot +abelowdot +Ahook +ahook +Acircumflexacute +acircumflexacute +Acircumflexgrave +acircumflexgrave +Acircumflexhook +acircumflexhook +Acircumflextilde +acircumflextilde +Acircumflexb",
    "elowdot +acircumflexbelowdot +Abreveacute +abreveacute +Abrevegrave +abrevegrave +Abrevehook +abrevehook +Abrevetilde +abrevetilde +Abrevebelowdot +abrevebelowdot +Ebelowdot +ebelowdot +Ehook +ehook +",
    "Etilde +etilde +Ecircumflexacute +ecircumflexacute +Ecircumflexgrave +ecircumflexgrave +Ecircumflexhook +ecircumflexhook +Ecircumflextilde +ecircumflextilde +Ecircumflexbelowdot +ecircumflexbelowdot +",
    "Ihook +ihook +Ibelowdot +ibelowdot +Obelowdot +obelowdot +Ohook +ohook +Ocircumflexacute +ocircumflexacute +Ocircumflexgrave +ocircumflexgrave +Ocircumflexhook +ocircumflexhook +Ocircumflextilde +ocir",
    "cumflextilde +Ocircumflexbelowdot +ocircumflexbelowdot +Ohornacute +ohornacute +Ohorngrave +ohorngrave +Ohornhook +ohornhook +Ohorntilde +ohorntilde +Ohornbelowdot +ohornbelowdot +Ubelowdot +ubelowdot",
    " +Uhook +uhook +Uhornacute +uhornacute +Uhorngrave +uhorngrave +Uhornhook +uhornhook +Uhorntilde +uhorntilde +Uhornbelowdot +uhornbelowdot +Ygrave +ygrave +Ybelowdot +ybelowdot +Yhook +yhook +Ytilde +",
    "ytilde 1002070:zerosuperior 1002074:foursuperior +fivesuperior +sixsuperior +sevensuperior +eightsuperior +ninesuperior 1002080:zerosubscript +onesubscript +twosubscript +threesubscript +foursubscript",
    " +fivesubscript +sixsubscript +sevensubscript +eightsubscript +ninesubscript 10020a0:EcuSign +ColonSign +CruzeiroSign +FFrancSign +LiraSign +MillSign +NairaSign +PesetaSign +RupeeSign +WonSign +NewShe",
    "qelSign +DongSign 1002202:partdifferential 1002205:emptyset 1002208:elementof +notelementof 100220b:containsas 100221a:squareroot +cuberoot +fourthroot 100222c:dintegral +tintegral 1002235:because 100",
    "2247:notapproxeq +approxeq 1002262:notidentical +stricteq 1002800:braille_blank +braille_dots_1 +braille_dots_2 +braille_dots_12 +braille_dots_3 +braille_dots_13 +braille_dots_23 +braille_dots_123 +br",
    "aille_dots_4 +braille_dots_14 +braille_dots_24 +braille_dots_124 +braille_dots_34 +braille_dots_134 +braille_dots_234 +braille_dots_1234 +braille_dots_5 +braille_dots_15 +braille_dots_25 +braille_dots",
    "_125 +braille_dots_35 +braille_dots_135 +braille_dots_235 +braille_dots_1235 +braille_dots_45 +braille_dots_145 +braille_dots_245 +braille_dots_1245 +braille_dots_345 +braille_dots_1345 +braille_dots_",
    "2345 +braille_dots_12345 +braille_dots_6 +braille_dots_16 +braille_dots_26 +braille_dots_126 +braille_dots_36 +braille_dots_136 +braille_dots_236 +braille_dots_1236 +braille_dots_46 +braille_dots_146 ",
    "+braille_dots_246 +braille_dots_1246 +braille_dots_346 +braille_dots_1346 +braille_dots_2346 +braille_dots_12346 +braille_dots_56 +braille_dots_156 +braille_dots_256 +braille_dots_1256 +braille_dots_3",
    "56 +braille_dots_1356 +braille_dots_2356 +braille_dots_12356 +braille_dots_456 +braille_dots_1456 +braille_dots_2456 +braille_dots_12456 +braille_dots_3456 +braille_dots_13456 +braille_dots_23456 +bra",
    "ille_dots_123456 +braille_dots_7 +braille_dots_17 +braille_dots_27 +braille_dots_127 +braille_dots_37 +braille_dots_137 +braille_dots_237 +braille_dots_1237 +braille_dots_47 +braille_dots_147 +braille",
    "_dots_247 +braille_dots_1247 +braille_dots_347 +braille_dots_1347 +braille_dots_2347 +braille_dots_12347 +braille_dots_57 +braille_dots_157 +braille_dots_257 +braille_dots_1257 +braille_dots_357 +brai",
    "lle_dots_1357 +braille_dots_2357 +braille_dots_12357 +braille_dots_457 +braille_dots_1457 +braille_dots_2457 +braille_dots_12457 +braille_dots_3457 +braille_dots_13457 +braille_dots_23457 +braille_dot",
    "s_123457 +braille_dots_67 +braille_dots_167 +braille_dots_267 +braille_dots_1267 +braille_dots_367 +braille_dots_1367 +braille_dots_2367 +braille_dots_12367 +braille_dots_467 +braille_dots_1467 +brail",
    "le_dots_2467 +braille_dots_12467 +braille_dots_3467 +braille_dots_13467 +braille_dots_23467 +braille_dots_123467 +braille_dots_567 +braille_dots_1567 +braille_dots_2567 +braille_dots_12567 +braille_do",
    "ts_3567 +braille_dots_13567 +braille_dots_23567 +braille_dots_123567 +braille_dots_4567 +braille_dots_14567 +braille_dots_24567 +braille_dots_124567 +braille_dots_34567 +braille_dots_134567 +braille_d",
    "ots_234567 +braille_dots_1234567 +braille_dots_8 +braille_dots_18 +braille_dots_28 +braille_dots_128 +braille_dots_38 +braille_dots_138 +braille_dots_238 +braille_dots_1238 +braille_dots_48 +braille_d",
    "ots_148 +braille_dots_248 +braille_dots_1248 +braille_dots_348 +braille_dots_1348 +braille_dots_2348 +braille_dots_12348 +braille_dots_58 +braille_dots_158 +braille_dots_258 +braille_dots_1258 +braill",
    "e_dots_358 +braille_dots_1358 +braille_dots_2358 +braille_dots_12358 +braille_dots_458 +braille_dots_1458 +braille_dots_2458 +braille_dots_12458 +braille_dots_3458 +braille_dots_13458 +braille_dots_23",
    "458 +braille_dots_123458 +braille_dots_68 +braille_dots_168 +braille_dots_268 +braille_dots_1268 +braille_dots_368 +braille_dots_1368 +braille_dots_2368 +braille_dots_12368 +braille_dots_468 +braille_",
    "dots_1468 +braille_dots_2468 +braille_dots_12468 +braille_dots_3468 +braille_dots_13468 +braille_dots_23468 +braille_dots_123468 +braille_dots_568 +braille_dots_1568 +braille_dots_2568 +braille_dots_1",
    "2568 +braille_dots_3568 +braille_dots_13568 +braille_dots_23568 +braille_dots_123568 +braille_dots_4568 +braille_dots_14568 +braille_dots_24568 +braille_dots_124568 +braille_dots_34568 +braille_dots_1",
    "34568 +braille_dots_234568 +braille_dots_1234568 +braille_dots_78 +braille_dots_178 +braille_dots_278 +braille_dots_1278 +braille_dots_378 +braille_dots_1378 +braille_dots_2378 +braille_dots_12378 +br",
    "aille_dots_478 +braille_dots_1478 +braille_dots_2478 +braille_dots_12478 +braille_dots_3478 +braille_dots_13478 +braille_dots_23478 +braille_dots_123478 +braille_dots_578 +braille_dots_1578 +braille_d",
    "ots_2578 +braille_dots_12578 +braille_dots_3578 +braille_dots_13578 +braille_dots_23578 +braille_dots_123578 +braille_dots_4578 +braille_dots_14578 +braille_dots_24578 +braille_dots_124578 +braille_do",
    "ts_34578 +braille_dots_134578 +braille_dots_234578 +braille_dots_1234578 +braille_dots_678 +braille_dots_1678 +braille_dots_2678 +braille_dots_12678 +braille_dots_3678 +braille_dots_13678 +braille_dot",
    "s_23678 +braille_dots_123678 +braille_dots_4678 +braille_dots_14678 +braille_dots_24678 +braille_dots_124678 +braille_dots_34678 +braille_dots_134678 +braille_dots_234678 +braille_dots_1234678 +braill",
    "e_dots_5678 +braille_dots_15678 +braille_dots_25678 +braille_dots_125678 +braille_dots_35678 +braille_dots_135678 +braille_dots_235678 +braille_dots_1235678 +braille_dots_45678 +braille_dots_145678 +b",
    "raille_dots_245678 +braille_dots_1245678 +braille_dots_345678 +braille_dots_1345678 +braille_dots_2345678 +braille_dots_12345678 1008fe01:Switch_VT_1 +Switch_VT_2 +Switch_VT_3 +Switch_VT_4 +Switch_VT_",
    "5 +Switch_VT_6 +Switch_VT_7 +Switch_VT_8 +Switch_VT_9 +Switch_VT_10 +Switch_VT_11 +Switch_VT_12 1008fe20:Ungrab +ClearGrab +Next_VMode +Prev_VMode +LogWindowTree +LogGrabInfo 1008ff01:ModeLock +MonBri",
    "ghtnessUp +MonBrightnessDown +KbdLightOnOff +KbdBrightnessUp +KbdBrightnessDown 1008ff10:Standby +AudioLowerVolume +AudioMute +AudioRaiseVolume +AudioPlay +AudioStop +AudioPrev +AudioNext +HomePage +M",
    "ail +Start +Search +AudioRecord +Calculator +Memo +ToDoList +Calendar +PowerDown +ContrastAdjust +RockerUp +RockerDown +RockerEnter +Back +Forward +Stop +Refresh +PowerOff +WakeUp +Eject +ScreenSaver ",
    "+WWW +Sleep +Favorites +AudioPause +AudioMedia +MyComputer +VendorHome +LightBulb +Shop +History +OpenURL +AddFavorite +HotLinks +BrightnessAdjust +Finance +Community +AudioRewind +BackForward +Launch",
    "0 +Launch1 +Launch2 +Launch3 +Launch4 +Launch5 +Launch6 +Launch7 +Launch8 +Launch9 +LaunchA +LaunchB +LaunchC +LaunchD +LaunchE +LaunchF +ApplicationLeft +ApplicationRight +Book +CD 1008ff55:WindowCle",
    "ar +Close +Copy +Cut +Display +DOS +Documents +Excel +Explorer +Game +Go +iTouch +LogOff +Market +Meeting 1008ff65:MenuKB +MenuPB +MySites +New +News +OfficeHome +Open +Option +Paste +Phone 1008ff72:R",
    "eply +Reload +RotateWindows +RotationPB +RotationKB +Save +ScrollUp +ScrollDown +ScrollClick +Send +Spell +SplitScreen +Support +TaskPane +Terminal +Tools +Travel 1008ff84:UserPB +User1KB +User2KB +Vi",
    "deo +WheelButton +Word +Xfer +ZoomIn +ZoomOut +Away +Messenger +WebCam +MailForward +Pictures +Music +Battery +Bluetooth +WLAN +UWB +AudioForward +AudioRepeat +AudioRandomPlay +Subtitle +AudioCycleTra",
    "ck +CycleAngle +FrameBack +FrameForward +Time +SelectButton +View +TopMenu +Red +Green +Yellow +Blue +Suspend +Hibernate +TouchpadToggle 1008ffb0:TouchpadOn +TouchpadOff +AudioMicMute ffffff:VoidSymbo",
    "l",
);

#[rustfmt::skip]
const UNICODE_SIMPLE_UPPER_DATA: &str = concat!(
    "61-7A:-32 B5:743 E0-F6:-32 F8-FE:-32 FF:121 101-12F/2:-1 131:-232 133-137/2:-1 13A-148/2:-1 14B-177/2:-1 17A-17E/2:-1 17F:-300 180:195 183-185/2:-1 188:-1 18C:-1 192:-1 195:97 199:-1 19A:163 19B:42561",
    " 19E:130 1A1-1A5/2:-1 1A8:-1 1AD:-1 1B0:-1 1B4-1B6/2:-1 1B9:-1 1BD:-1 1BF:56 1C5:-1 1C6:-2 1C8:-1 1C9:-2 1CB:-1 1CC:-2 1CE-1DC/2:-1 1DD:-79 1DF-1EF/2:-1 1F2:-1 1F3:-2 1F5:-1 1F9-21F/2:-1 223-233/2:-1 ",
    "23C:-1 23F-240:10815 242:-1 247-24F/2:-1 250:10783 251:10780 252:10782 253:-210 254:-206 256-257:-205 259:-202 25B:-203 25C:42319 260:-205 261:42315 263:-207 264:42343 265:42280 266:42308 268:-209 269",
    ":-211 26A:42308 26B:10743 26C:42305 26F:-211 271:10749 272:-213 275:-214 27D:10727 280:-218 282:42307 283:-218 287:42282 288:-218 289:-69 28A-28B:-217 28C:-71 292:-219 29D:42261 29E:42258 345:84 371-3",
    "73/2:-1 377:-1 37B-37D:130 3AC:-38 3AD-3AF:-37 3B1-3C1:-32 3C2:-31 3C3-3CB:-32 3CC:-64 3CD-3CE:-63 3D0:-62 3D1:-57 3D5:-47 3D6:-54 3D7:-8 3D9-3EF/2:-1 3F0:-86 3F1:-80 3F2:7 3F3:-116 3F5:-96 3F8:-1 3FB",
    ":-1 430-44F:-32 450-45F:-80 461-481/2:-1 48B-4BF/2:-1 4C2-4CE/2:-1 4CF:-15 4D1-52F/2:-1 561-586:-48 10D0-10FA:3008 10FD-10FF:3008 13F8-13FD:-8 1C80:-6254 1C81:-6253 1C82:-6244 1C83-1C84:-6242 1C85:-62",
    "43 1C86:-6236 1C87:-6181 1C88:35266 1C8A:-1 1D79:35332 1D7D:3814 1D8E:35384 1E01-1E95/2:-1 1E9B:-59 1EA1-1EFF/2:-1 1F00-1F07:8 1F10-1F15:8 1F20-1F27:8 1F30-1F37:8 1F40-1F45:8 1F51-1F57/2:8 1F60-1F67:8",
    " 1F70-1F71:74 1F72-1F75:86 1F76-1F77:100 1F78-1F79:128 1F7A-1F7B:112 1F7C-1F7D:126 1F80-1F87:8 1F90-1F97:8 1FA0-1FA7:8 1FB0-1FB1:8 1FB3:9 1FBE:-7205 1FC3:9 1FD0-1FD1:8 1FE0-1FE1:8 1FE5:7 1FF3:9 214E:-",
    "28 2170-217F:-16 2184:-1 24D0-24E9:-26 2C30-2C5F:-48 2C61:-1 2C65:-10795 2C66:-10792 2C68-2C6C/2:-1 2C73:-1 2C76:-1 2C81-2CE3/2:-1 2CEC-2CEE/2:-1 2CF3:-1 2D00-2D25:-7264 2D27:-7264 2D2D:-7264 A641-A66",
    "D/2:-1 A681-A69B/2:-1 A723-A72F/2:-1 A733-A76F/2:-1 A77A-A77C/2:-1 A77F-A787/2:-1 A78C:-1 A791-A793/2:-1 A794:48 A797-A7A9/2:-1 A7B5-A7C3/2:-1 A7C8-A7CA/2:-1 A7CD:-1 A7D1:-1 A7D7-A7DB/2:-1 A7F6:-1 AB5",
    "3:-928 AB70-ABBF:-38864 FF41-FF5A:-32 10428-1044F:-40 104D8-104FB:-40 10597-105A1:-39 105A3-105B1:-39 105B3-105B9:-39 105BB-105BC:-39 10CC0-10CF2:-64 10D70-10D85:-32 118C0-118DF:-32 16E60-16E7F:-32 1E",
    "922-1E943:-34",
);

#[rustfmt::skip]
const UNICODE_SIMPLE_LOWER_DATA: &str = concat!(
    "41-5A:32 C0-D6:32 D8-DE:32 100-12E/2:1 130:-199 132-136/2:1 139-147/2:1 14A-176/2:1 178:-121 179-17D/2:1 181:210 182-184/2:1 186:206 187:1 189-18A:205 18B:1 18E:79 18F:202 190:203 191:1 193:205 194:20",
    "7 196:211 197:209 198:1 19C:211 19D:213 19F:214 1A0-1A4/2:1 1A6:218 1A7:1 1A9:218 1AC:1 1AE:218 1AF:1 1B1-1B2:217 1B3-1B5/2:1 1B7:219 1B8:1 1BC:1 1C4:2 1C5:1 1C7:2 1C8:1 1CA:2 1CB-1DB/2:1 1DE-1EE/2:1 ",
    "1F1:2 1F2-1F4/2:1 1F6:-97 1F7:-56 1F8-21E/2:1 220:-130 222-232/2:1 23A:10795 23B:1 23D:-163 23E:10792 241:1 243:-195 244:69 245:71 246-24E/2:1 370-372/2:1 376:1 37F:116 386:38 388-38A:37 38C:64 38E-38",
    "F:63 391-3A1:32 3A3-3AB:32 3CF:8 3D8-3EE/2:1 3F4:-60 3F7:1 3F9:-7 3FA:1 3FD-3FF:-130 400-40F:80 410-42F:32 460-480/2:1 48A-4BE/2:1 4C0:15 4C1-4CD/2:1 4D0-52E/2:1 531-556:48 10A0-10C5:7264 10C7:7264 10",
    "CD:7264 13A0-13EF:38864 13F0-13F5:8 1C89:1 1C90-1CBA:-3008 1CBD-1CBF:-3008 1E00-1E94/2:1 1E9E:-7615 1EA0-1EFE/2:1 1F08-1F0F:-8 1F18-1F1D:-8 1F28-1F2F:-8 1F38-1F3F:-8 1F48-1F4D:-8 1F59-1F5F/2:-8 1F68-1",
    "F6F:-8 1F88-1F8F:-8 1F98-1F9F:-8 1FA8-1FAF:-8 1FB8-1FB9:-8 1FBA-1FBB:-74 1FBC:-9 1FC8-1FCB:-86 1FCC:-9 1FD8-1FD9:-8 1FDA-1FDB:-100 1FE8-1FE9:-8 1FEA-1FEB:-112 1FEC:-7 1FF8-1FF9:-128 1FFA-1FFB:-126 1FF",
    "C:-9 2126:-7517 212A:-8383 212B:-8262 2132:28 2160-216F:16 2183:1 24B6-24CF:26 2C00-2C2F:48 2C60:1 2C62:-10743 2C63:-3814 2C64:-10727 2C67-2C6B/2:1 2C6D:-10780 2C6E:-10749 2C6F:-10783 2C70:-10782 2C72",
    ":1 2C75:1 2C7E-2C7F:-10815 2C80-2CE2/2:1 2CEB-2CED/2:1 2CF2:1 A640-A66C/2:1 A680-A69A/2:1 A722-A72E/2:1 A732-A76E/2:1 A779-A77B/2:1 A77D:-35332 A77E-A786/2:1 A78B:1 A78D:-42280 A790-A792/2:1 A796-A7A8",
    "/2:1 A7AA:-42308 A7AB:-42319 A7AC:-42315 A7AD:-42305 A7AE:-42308 A7B0:-42258 A7B1:-42282 A7B2:-42261 A7B3:928 A7B4-A7C2/2:1 A7C4:-48 A7C5:-42307 A7C6:-35384 A7C7-A7C9/2:1 A7CB:-42343 A7CC:1 A7D0:1 A7D",
    "6-A7DA/2:1 A7DC:-42561 A7F5:1 FF21-FF3A:32 10400-10427:40 104B0-104D3:40 10570-1057A:39 1057C-1058A:39 1058C-10592:39 10594-10595:39 10C80-10CB2:64 10D50-10D65:32 118A0-118BF:32 16E40-16E5F:32 1E900-1",
    "E921:34",
);

#[rustfmt::skip]
const UNICODE_SPACE_SEPARATOR_RANGES_DATA: &str = concat!(
    "20 a0 1680 2000-200a 202f 205f 3000",
);

#[rustfmt::skip]
const UNICODE_GRAPHIC_RANGES_DATA: &str = concat!(
    "21-7e a1-ac ae-377 37a-37f 384-38a 38c 38e-3a1 3a3-52f 531-556 559-58a 58d-58f 591-5c7 5d0-5ea 5ef-5f4 606-61b 61d-6dc 6de-70d 710-74a 74d-7b1 7c0-7fa 7fd-82d 830-83e 840-85b 85e 860-86a 870-88e 897-8",
    "e1 8e3-983 985-98c 98f-990 993-9a8 9aa-9b0 9b2 9b6-9b9 9bc-9c4 9c7-9c8 9cb-9ce 9d7 9dc-9dd 9df-9e3 9e6-9fe a01-a03 a05-a0a a0f-a10 a13-a28 a2a-a30 a32-a33 a35-a36 a38-a39 a3c a3e-a42 a47-a48 a4b-a4d a",
    "51 a59-a5c a5e a66-a76 a81-a83 a85-a8d a8f-a91 a93-aa8 aaa-ab0 ab2-ab3 ab5-ab9 abc-ac5 ac7-ac9 acb-acd ad0 ae0-ae3 ae6-af1 af9-aff b01-b03 b05-b0c b0f-b10 b13-b28 b2a-b30 b32-b33 b35-b39 b3c-b44 b47-b",
    "48 b4b-b4d b55-b57 b5c-b5d b5f-b63 b66-b77 b82-b83 b85-b8a b8e-b90 b92-b95 b99-b9a b9c b9e-b9f ba3-ba4 ba8-baa bae-bb9 bbe-bc2 bc6-bc8 bca-bcd bd0 bd7 be6-bfa c00-c0c c0e-c10 c12-c28 c2a-c39 c3c-c44 c",
    "46-c48 c4a-c4d c55-c56 c58-c5a c5d c60-c63 c66-c6f c77-c8c c8e-c90 c92-ca8 caa-cb3 cb5-cb9 cbc-cc4 cc6-cc8 cca-ccd cd5-cd6 cdd-cde ce0-ce3 ce6-cef cf1-cf3 d00-d0c d0e-d10 d12-d44 d46-d48 d4a-d4f d54-d",
    "63 d66-d7f d81-d83 d85-d96 d9a-db1 db3-dbb dbd dc0-dc6 dca dcf-dd4 dd6 dd8-ddf de6-def df2-df4 e01-e3a e3f-e5b e81-e82 e84 e86-e8a e8c-ea3 ea5 ea7-ebd ec0-ec4 ec6 ec8-ece ed0-ed9 edc-edf f00-f47 f49-f",
    "6c f71-f97 f99-fbc fbe-fcc fce-fda 1000-10c5 10c7 10cd 10d0-1248 124a-124d 1250-1256 1258 125a-125d 1260-1288 128a-128d 1290-12b0 12b2-12b5 12b8-12be 12c0 12c2-12c5 12c8-12d6 12d8-1310 1312-1315 1318-",
    "135a 135d-137c 1380-1399 13a0-13f5 13f8-13fd 1400-167f 1681-169c 16a0-16f8 1700-1715 171f-1736 1740-1753 1760-176c 176e-1770 1772-1773 1780-17dd 17e0-17e9 17f0-17f9 1800-180d 180f-1819 1820-1878 1880-",
    "18aa 18b0-18f5 1900-191e 1920-192b 1930-193b 1940 1944-196d 1970-1974 1980-19ab 19b0-19c9 19d0-19da 19de-1a1b 1a1e-1a5e 1a60-1a7c 1a7f-1a89 1a90-1a99 1aa0-1aad 1ab0-1ace 1b00-1b4c 1b4e-1bf3 1bfc-1c37 ",
    "1c3b-1c49 1c4d-1c8a 1c90-1cba 1cbd-1cc7 1cd0-1cfa 1d00-1f15 1f18-1f1d 1f20-1f45 1f48-1f4d 1f50-1f57 1f59 1f5b 1f5d 1f5f-1f7d 1f80-1fb4 1fb6-1fc4 1fc6-1fd3 1fd6-1fdb 1fdd-1fef 1ff2-1ff4 1ff6-1ffe 2010-",
    "2029 2030-205e 2070-2071 2074-208e 2090-209c 20a0-20c0 20d0-20f0 2100-218b 2190-2429 2440-244a 2460-2b73 2b76-2b95 2b97-2cf3 2cf9-2d25 2d27 2d2d 2d30-2d67 2d6f-2d70 2d7f-2d96 2da0-2da6 2da8-2dae 2db0-",
    "2db6 2db8-2dbe 2dc0-2dc6 2dc8-2dce 2dd0-2dd6 2dd8-2dde 2de0-2e5d 2e80-2e99 2e9b-2ef3 2f00-2fd5 2ff0-2fff 3001-303f 3041-3096 3099-30ff 3105-312f 3131-318e 3190-31e5 31ef-321e 3220-a48c a490-a4c6 a4d0-",
    "a62b a640-a6f7 a700-a7cd a7d0-a7d1 a7d3 a7d5-a7dc a7f2-a82c a830-a839 a840-a877 a880-a8c5 a8ce-a8d9 a8e0-a953 a95f-a97c a980-a9cd a9cf-a9d9 a9de-a9fe aa00-aa36 aa40-aa4d aa50-aa59 aa5c-aac2 aadb-aaf6 ",
    "ab01-ab06 ab09-ab0e ab11-ab16 ab20-ab26 ab28-ab2e ab30-ab6b ab70-abed abf0-abf9 ac00-d7a3 d7b0-d7c6 d7cb-d7fb e000-fa6d fa70-fad9 fb00-fb06 fb13-fb17 fb1d-fb36 fb38-fb3c fb3e fb40-fb41 fb43-fb44 fb46-",
    "fbc2 fbd3-fd8f fd92-fdc7 fdcf fdf0-fe19 fe20-fe52 fe54-fe66 fe68-fe6b fe70-fe74 fe76-fefc ff01-ffbe ffc2-ffc7 ffca-ffcf ffd2-ffd7 ffda-ffdc ffe0-ffe6 ffe8-ffee fffc-fffd 10000-1000b 1000d-10026 10028-",
    "1003a 1003c-1003d 1003f-1004d 10050-1005d 10080-100fa 10100-10102 10107-10133 10137-1018e 10190-1019c 101a0 101d0-101fd 10280-1029c 102a0-102d0 102e0-102fb 10300-10323 1032d-1034a 10350-1037a 10380-10",
    "39d 1039f-103c3 103c8-103d5 10400-1049d 104a0-104a9 104b0-104d3 104d8-104fb 10500-10527 10530-10563 1056f-1057a 1057c-1058a 1058c-10592 10594-10595 10597-105a1 105a3-105b1 105b3-105b9 105bb-105bc 105c",
    "0-105f3 10600-10736 10740-10755 10760-10767 10780-10785 10787-107b0 107b2-107ba 10800-10805 10808 1080a-10835 10837-10838 1083c 1083f-10855 10857-1089e 108a7-108af 108e0-108f2 108f4-108f5 108fb-1091b ",
    "1091f-10939 1093f 10980-109b7 109bc-109cf 109d2-10a03 10a05-10a06 10a0c-10a13 10a15-10a17 10a19-10a35 10a38-10a3a 10a3f-10a48 10a50-10a58 10a60-10a9f 10ac0-10ae6 10aeb-10af6 10b00-10b35 10b39-10b55 10",
    "b58-10b72 10b78-10b91 10b99-10b9c 10ba9-10baf 10c00-10c48 10c80-10cb2 10cc0-10cf2 10cfa-10d27 10d30-10d39 10d40-10d65 10d69-10d85 10d8e-10d8f 10e60-10e7e 10e80-10ea9 10eab-10ead 10eb0-10eb1 10ec2-10ec",
    "4 10efc-10f27 10f30-10f59 10f70-10f89 10fb0-10fcb 10fe0-10ff6 11000-1104d 11052-11075 1107f-110bc 110be-110c2 110d0-110e8 110f0-110f9 11100-11134 11136-11147 11150-11176 11180-111df 111e1-111f4 11200-",
    "11211 11213-11241 11280-11286 11288 1128a-1128d 1128f-1129d 1129f-112a9 112b0-112ea 112f0-112f9 11300-11303 11305-1130c 1130f-11310 11313-11328 1132a-11330 11332-11333 11335-11339 1133b-11344 11347-11",
    "348 1134b-1134d 11350 11357 1135d-11363 11366-1136c 11370-11374 11380-11389 1138b 1138e 11390-113b5 113b7-113c0 113c2 113c5 113c7-113ca 113cc-113d5 113d7-113d8 113e1-113e2 11400-1145b 1145d-11461 1148",
    "0-114c7 114d0-114d9 11580-115b5 115b8-115dd 11600-11644 11650-11659 11660-1166c 11680-116b9 116c0-116c9 116d0-116e3 11700-1171a 1171d-1172b 11730-11746 11800-1183b 118a0-118f2 118ff-11906 11909 1190c-",
    "11913 11915-11916 11918-11935 11937-11938 1193b-11946 11950-11959 119a0-119a7 119aa-119d7 119da-119e4 11a00-11a47 11a50-11aa2 11ab0-11af8 11b00-11b09 11bc0-11be1 11bf0-11bf9 11c00-11c08 11c0a-11c36 11",
    "c38-11c45 11c50-11c6c 11c70-11c8f 11c92-11ca7 11ca9-11cb6 11d00-11d06 11d08-11d09 11d0b-11d36 11d3a 11d3c-11d3d 11d3f-11d47 11d50-11d59 11d60-11d65 11d67-11d68 11d6a-11d8e 11d90-11d91 11d93-11d98 11da",
    "0-11da9 11ee0-11ef8 11f00-11f10 11f12-11f3a 11f3e-11f5a 11fb0 11fc0-11ff1 11fff-12399 12400-1246e 12470-12474 12480-12543 12f90-12ff2 13000-1342f 13440-13455 13460-143fa 14400-14646 16100-16139 16800-",
    "16a38 16a40-16a5e 16a60-16a69 16a6e-16abe 16ac0-16ac9 16ad0-16aed 16af0-16af5 16b00-16b45 16b50-16b59 16b5b-16b61 16b63-16b77 16b7d-16b8f 16d40-16d79 16e40-16e9a 16f00-16f4a 16f4f-16f87 16f8f-16f9f 16",
    "fe0-16fe4 16ff0-16ff1 17000-187f7 18800-18cd5 18cff-18d08 1aff0-1aff3 1aff5-1affb 1affd-1affe 1b000-1b122 1b132 1b150-1b152 1b155 1b164-1b167 1b170-1b2fb 1bc00-1bc6a 1bc70-1bc7c 1bc80-1bc88 1bc90-1bc9",
    "9 1bc9c-1bc9f 1cc00-1ccf9 1cd00-1ceb3 1cf00-1cf2d 1cf30-1cf46 1cf50-1cfc3 1d000-1d0f5 1d100-1d126 1d129-1d172 1d17b-1d1ea 1d200-1d245 1d2c0-1d2d3 1d2e0-1d2f3 1d300-1d356 1d360-1d378 1d400-1d454 1d456-",
    "1d49c 1d49e-1d49f 1d4a2 1d4a5-1d4a6 1d4a9-1d4ac 1d4ae-1d4b9 1d4bb 1d4bd-1d4c3 1d4c5-1d505 1d507-1d50a 1d50d-1d514 1d516-1d51c 1d51e-1d539 1d53b-1d53e 1d540-1d544 1d546 1d54a-1d550 1d552-1d6a5 1d6a8-1d",
    "7cb 1d7ce-1da8b 1da9b-1da9f 1daa1-1daaf 1df00-1df1e 1df25-1df2a 1e000-1e006 1e008-1e018 1e01b-1e021 1e023-1e024 1e026-1e02a 1e030-1e06d 1e08f 1e100-1e12c 1e130-1e13d 1e140-1e149 1e14e-1e14f 1e290-1e2a",
    "e 1e2c0-1e2f9 1e2ff 1e4d0-1e4f9 1e5d0-1e5fa 1e5ff 1e7e0-1e7e6 1e7e8-1e7eb 1e7ed-1e7ee 1e7f0-1e7fe 1e800-1e8c4 1e8c7-1e8d6 1e900-1e94b 1e950-1e959 1e95e-1e95f 1ec71-1ecb4 1ed01-1ed3d 1ee00-1ee03 1ee05-",
    "1ee1f 1ee21-1ee22 1ee24 1ee27 1ee29-1ee32 1ee34-1ee37 1ee39 1ee3b 1ee42 1ee47 1ee49 1ee4b 1ee4d-1ee4f 1ee51-1ee52 1ee54 1ee57 1ee59 1ee5b 1ee5d 1ee5f 1ee61-1ee62 1ee64 1ee67-1ee6a 1ee6c-1ee72 1ee74-1e",
    "e77 1ee79-1ee7c 1ee7e 1ee80-1ee89 1ee8b-1ee9b 1eea1-1eea3 1eea5-1eea9 1eeab-1eebb 1eef0-1eef1 1f000-1f02b 1f030-1f093 1f0a0-1f0ae 1f0b1-1f0bf 1f0c1-1f0cf 1f0d1-1f0f5 1f100-1f1ad 1f1e6-1f202 1f210-1f23",
    "b 1f240-1f248 1f250-1f251 1f260-1f265 1f300-1f6d7 1f6dc-1f6ec 1f6f0-1f6fc 1f700-1f776 1f77b-1f7d9 1f7e0-1f7eb 1f7f0 1f800-1f80b 1f810-1f847 1f850-1f859 1f860-1f887 1f890-1f8ad 1f8b0-1f8bb 1f8c0-1f8c1 ",
    "1f900-1fa53 1fa60-1fa6d 1fa70-1fa7c 1fa80-1fa89 1fa8f-1fac6 1face-1fadc 1fadf-1fae9 1faf0-1faf8 1fb00-1fb92 1fb94-1fbf9 20000-2a6df 2a700-2b739 2b740-2b81d 2b820-2cea1 2ceb0-2ebe0 2ebf0-2ee5d 2f800-2f",
    "a1d 30000-3134a 31350-323af e0100-e01ef f0000-ffffd 100000-10fffd",
);
