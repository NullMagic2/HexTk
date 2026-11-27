//! Module: hex_toolkit.tests.fake_alsa.hw_params
//! Purpose: Refine and choose snd_pcm_hw_params records the way Linux v6.12 does for a fake PCM.
//! Created: 2026-11-25
//! Architecture: Translates the interval/mask arithmetic of sound/core/pcm_lib.c and the rule
//! graph, refine, choose and fixup steps of sound/core/pcm_native.c into safe Rust over decoded
//! records. The driver constraints come from FakePcmCapabilities; rules run to a fixed point
//! with the kernel's rstamp/vstamp gating, so replies stay consistent across dependent axes.
//! Simplifications: no driver-private rules besides the optional rate list, no MSBITS_MAX
//! subformat handling, mmap support is the declared MMAP info bit.

use super::abi::{
    HW_CMASK, HW_FIFO_SIZE, HW_FLAGS, HW_INFO, HW_INTERVALS, HW_MASKS, HW_MSBITS, HW_RATE_DEN,
    HW_RATE_NUM, HW_RMASK, INT_BYTES, INTERVAL_BYTES, INTERVAL_COUNT, INTERVAL_EMPTY,
    INTERVAL_INTEGER, INTERVAL_OPEN_MAX, INTERVAL_OPEN_MIN, MASK_BYTES, MASK_COUNT, MASK_WORDS,
    PCM_FORMAT_FLOAT_BE, PCM_FORMAT_FLOAT_LE, PCM_FORMAT_FLOAT64_BE, PCM_FORMAT_FLOAT64_LE,
    PCM_FORMAT_LAST, PCM_FORMAT_S8, PCM_FORMAT_S16_LE, PCM_FORMAT_S18_3LE, PCM_FORMAT_S20_3LE,
    PCM_FORMAT_S20_LE, PCM_FORMAT_S24_3LE, PCM_FORMAT_S24_LE, PCM_FORMAT_S32_LE, PCM_FORMAT_U8,
    PCM_FORMAT_U16_BE, PCM_FORMAT_U18_3BE, PCM_FORMAT_U20_3BE, PCM_FORMAT_U20_BE,
    PCM_FORMAT_U24_3BE, PCM_FORMAT_U24_BE, PCM_FORMAT_U32_BE, PCM_INFO_DRAIN_TRIGGER,
    PCM_INFO_FIFO_IN_FRAMES, PCM_INFO_MMAP, PCM_INFO_MMAP_VALID, get_u32, get_u64, put_u32,
    put_u64,
};

pub const PARAM_ACCESS: usize = 0;
pub const PARAM_FORMAT: usize = 1;
pub const PARAM_SUBFORMAT: usize = 2;
pub const PARAM_SAMPLE_BITS: usize = 8;
pub const PARAM_FRAME_BITS: usize = 9;
pub const PARAM_CHANNELS: usize = 10;
pub const PARAM_RATE: usize = 11;
pub const PARAM_PERIOD_TIME: usize = 12;
pub const PARAM_PERIOD_SIZE: usize = 13;
pub const PARAM_PERIOD_BYTES: usize = 14;
pub const PARAM_PERIODS: usize = 15;
pub const PARAM_BUFFER_TIME: usize = 16;
pub const PARAM_BUFFER_SIZE: usize = 17;
pub const PARAM_BUFFER_BYTES: usize = 18;
pub const PARAM_TICK_TIME: usize = 19;
const FIRST_INTERVAL: usize = PARAM_SAMPLE_BITS;
const LAST_PARAM: usize = PARAM_TICK_TIME;
const ALL_PARAMS: u32 = u32::MAX;
const BITS_PER_BYTE: u32 = 8;
const MICROSECONDS_PER_SECOND: u32 = 1_000_000;
const WORD_BITS: u32 = u32::BITS;

/// The kernel's snd_pcm_hw_params_choose order; buffer size takes the last value.
pub const CHOOSE_ORDER: [usize; 8] = [
    PARAM_ACCESS,
    PARAM_FORMAT,
    PARAM_SUBFORMAT,
    PARAM_CHANNELS,
    PARAM_RATE,
    PARAM_PERIOD_TIME,
    PARAM_BUFFER_SIZE,
    PARAM_TICK_TIME,
];

/// Linear formats of pcm_misc.c pcm_formats[]: (first, last, physical bits, significant bits).
const LINEAR_FORMATS: [(u32, u32, u32, u32); 10] = [
    (PCM_FORMAT_S8, PCM_FORMAT_U8, 8, 8),
    (PCM_FORMAT_S16_LE, PCM_FORMAT_U16_BE, 16, 16),
    (PCM_FORMAT_S24_LE, PCM_FORMAT_U24_BE, 32, 24),
    (PCM_FORMAT_S32_LE, PCM_FORMAT_U32_BE, 32, 32),
    (PCM_FORMAT_FLOAT_LE, PCM_FORMAT_FLOAT_BE, 32, 32),
    (PCM_FORMAT_FLOAT64_LE, PCM_FORMAT_FLOAT64_BE, 64, 64),
    (PCM_FORMAT_S20_LE, PCM_FORMAT_U20_BE, 32, 20),
    (PCM_FORMAT_S24_3LE, PCM_FORMAT_U24_3BE, 24, 24),
    (PCM_FORMAT_S20_3LE, PCM_FORMAT_U20_3BE, 24, 20),
    (PCM_FORMAT_S18_3LE, PCM_FORMAT_U18_3BE, 24, 18),
];

/// Physical and significant bits of a linear format; None for the rest (ignored like width <= 0).
pub fn format_widths(format: u32) -> Option<(u32, u32)> {
    LINEAR_FORMATS
        .iter()
        .find(|(first, last, _, _)| (*first..=*last).contains(&format))
        .map(|(_, _, physical, significant)| (*physical, *significant))
}

/// snd_interval: inclusive or open bounds plus the integer and empty flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Interval {
    pub min: u32,
    pub max: u32,
    pub open_min: bool,
    pub open_max: bool,
    pub integer: bool,
    pub empty: bool,
}

impl Interval {
    pub const ANY: Self = Self {
        min: 0,
        max: u32::MAX,
        open_min: false,
        open_max: false,
        integer: false,
        empty: false,
    };

    pub const fn range(min: u32, max: u32) -> Self {
        Self {
            min,
            max,
            open_min: false,
            open_max: false,
            integer: false,
            empty: false,
        }
    }

    pub const fn integer_range(min: u32, max: u32) -> Self {
        let mut interval = Self::range(min, max);
        interval.integer = true;
        interval
    }

    const NONE: Self = Self {
        min: 0,
        max: 0,
        open_min: false,
        open_max: false,
        integer: false,
        empty: true,
    };

    fn decode(record: &[u8], offset: usize) -> Self {
        let flags = get_u32(record, offset + 2 * INT_BYTES);
        Self {
            min: get_u32(record, offset),
            max: get_u32(record, offset + INT_BYTES),
            open_min: flags & INTERVAL_OPEN_MIN != 0,
            open_max: flags & INTERVAL_OPEN_MAX != 0,
            integer: flags & INTERVAL_INTEGER != 0,
            empty: flags & INTERVAL_EMPTY != 0,
        }
    }

    fn encode(&self, record: &mut [u8], offset: usize) {
        let flags = u32::from(self.open_min) * INTERVAL_OPEN_MIN
            | u32::from(self.open_max) * INTERVAL_OPEN_MAX
            | u32::from(self.integer) * INTERVAL_INTEGER
            | u32::from(self.empty) * INTERVAL_EMPTY;
        put_u32(record, offset, self.min);
        put_u32(record, offset + INT_BYTES, self.max);
        put_u32(record, offset + 2 * INT_BYTES, flags);
    }

    fn check_empty(&self) -> bool {
        self.min > self.max || (self.min == self.max && (self.open_min || self.open_max))
    }

    /// snd_interval_single: one value remains.
    pub fn single(&self) -> bool {
        self.min == self.max
            || (self.min.wrapping_add(1) == self.max && (self.open_min || self.open_max))
    }

    /// snd_interval_value: the remaining value of a single interval.
    pub fn value(&self) -> u32 {
        if self.open_min && !self.open_max {
            self.max
        } else {
            self.min
        }
    }

    fn contains(&self, value: u32) -> bool {
        !(self.min > value
            || (self.min == value && self.open_min)
            || self.max < value
            || (self.max == value && self.open_max))
    }

    /// snd_interval_refine: intersect with v; Ok(true) when this interval changed.
    fn refine(&mut self, v: &Interval) -> Result<bool, ()> {
        if self.empty {
            return Err(());
        }
        let mut changed = false;
        if self.min < v.min {
            self.min = v.min;
            self.open_min = v.open_min;
            changed = true;
        } else if self.min == v.min && !self.open_min && v.open_min {
            self.open_min = true;
            changed = true;
        }
        if self.max > v.max {
            self.max = v.max;
            self.open_max = v.open_max;
            changed = true;
        } else if self.max == v.max && !self.open_max && v.open_max {
            self.open_max = true;
            changed = true;
        }
        if !self.integer && v.integer {
            self.integer = true;
            changed = true;
        }
        if self.integer {
            if self.open_min {
                self.min = self.min.wrapping_add(1);
                self.open_min = false;
            }
            if self.open_max {
                self.max = self.max.wrapping_sub(1);
                self.open_max = false;
            }
        } else if !self.open_min && !self.open_max && self.min == self.max {
            self.integer = true;
        }
        if self.check_empty() {
            *self = Self::NONE;
            return Err(());
        }
        Ok(changed)
    }

    fn refine_first(&mut self) -> Result<bool, ()> {
        let last_max = self.max;
        if self.empty {
            return Err(());
        }
        if self.single() {
            return Ok(false);
        }
        self.max = self.min;
        if self.open_min {
            self.max = self.max.wrapping_add(1);
        }
        self.open_max = self.open_max && self.max >= last_max;
        Ok(true)
    }

    fn refine_last(&mut self) -> Result<bool, ()> {
        let last_min = self.min;
        if self.empty {
            return Err(());
        }
        if self.single() {
            return Ok(false);
        }
        self.min = self.max;
        if self.open_max {
            self.min = self.min.wrapping_sub(1);
        }
        self.open_min = self.open_min && self.min <= last_min;
        Ok(true)
    }
}

fn saturating_mul(a: u32, b: u32) -> u32 {
    a.checked_mul(b).unwrap_or(u32::MAX)
}

/// div32 and muldiv32 of pcm_lib.c: quotient plus remainder, UINT_MAX on a zero divisor.
fn div32(a: u32, b: u32) -> (u32, u32) {
    if b == 0 {
        return (u32::MAX, 0);
    }
    (a / b, a % b)
}

fn muldiv32(a: u32, b: u32, c: u32) -> (u32, u32) {
    if c == 0 {
        return (u32::MAX, 0);
    }
    let product = u64::from(a) * u64::from(b);
    let quotient = product / u64::from(c);
    if quotient >= u64::from(u32::MAX) {
        return (u32::MAX, 0);
    }
    (quotient as u32, (product % u64::from(c)) as u32)
}

fn interval_mul(a: &Interval, b: &Interval) -> Interval {
    if a.empty || b.empty {
        return Interval::NONE;
    }
    Interval {
        min: saturating_mul(a.min, b.min),
        max: saturating_mul(a.max, b.max),
        open_min: a.open_min || b.open_min,
        open_max: a.open_max || b.open_max,
        integer: a.integer && b.integer,
        empty: false,
    }
}

fn interval_div(a: &Interval, b: &Interval) -> Interval {
    if a.empty || b.empty {
        return Interval::NONE;
    }
    let (min, remainder) = div32(a.min, b.max);
    let mut result = Interval::range(min, u32::MAX);
    result.open_min = remainder != 0 || a.open_min || b.open_max;
    if b.min > 0 {
        let (max, remainder) = div32(a.max, b.min);
        result.max = max;
        if remainder != 0 {
            result.max = result.max.wrapping_add(1);
            result.open_max = true;
        } else {
            result.open_max = a.open_max || b.open_min;
        }
    }
    result
}

fn interval_muldivk(a: &Interval, b: &Interval, k: u32) -> Interval {
    if a.empty || b.empty {
        return Interval::NONE;
    }
    let (min, remainder) = muldiv32(a.min, b.min, k);
    let mut result = Interval::range(min, 0);
    result.open_min = remainder != 0 || a.open_min || b.open_min;
    let (max, remainder) = muldiv32(a.max, b.max, k);
    result.max = max;
    if remainder != 0 {
        result.max = result.max.wrapping_add(1);
        result.open_max = true;
    } else {
        result.open_max = a.open_max || b.open_max;
    }
    result
}

fn interval_mulkdiv(a: &Interval, k: u32, b: &Interval) -> Interval {
    if a.empty || b.empty {
        return Interval::NONE;
    }
    let (min, remainder) = muldiv32(a.min, k, b.max);
    let mut result = Interval::range(min, u32::MAX);
    result.open_min = remainder != 0 || a.open_min || b.open_max;
    if b.min > 0 {
        let (max, remainder) = muldiv32(a.max, k, b.min);
        result.max = max;
        if remainder != 0 {
            result.max = result.max.wrapping_add(1);
            result.open_max = true;
        } else {
            result.open_max = a.open_max || b.open_min;
        }
    }
    result
}

/// snd_mask: 256 native identities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mask {
    pub bits: [u32; MASK_WORDS],
}

impl Mask {
    pub const ANY: Self = Self {
        bits: [u32::MAX; MASK_WORDS],
    };

    pub fn of(values: &[u32]) -> Self {
        let mut mask = Self {
            bits: [0; MASK_WORDS],
        };
        for value in values {
            mask.bits[(value / WORD_BITS) as usize] |= 1 << (value % WORD_BITS);
        }
        mask
    }

    fn decode(record: &[u8], offset: usize) -> Self {
        let mut bits = [0; MASK_WORDS];
        for (index, word) in bits.iter_mut().enumerate() {
            *word = get_u32(record, offset + index * INT_BYTES);
        }
        Self { bits }
    }

    fn encode(&self, record: &mut [u8], offset: usize) {
        for (index, word) in self.bits.iter().enumerate() {
            put_u32(record, offset + index * INT_BYTES, *word);
        }
    }

    pub fn test(&self, value: u32) -> bool {
        value < WORD_BITS * MASK_WORDS as u32
            && self.bits[(value / WORD_BITS) as usize] & (1 << (value % WORD_BITS)) != 0
    }

    fn is_empty(&self) -> bool {
        self.bits.iter().all(|word| *word == 0)
    }

    fn min(&self) -> Option<u32> {
        (0..WORD_BITS * MASK_WORDS as u32).find(|value| self.test(*value))
    }

    pub fn single(&self) -> bool {
        self.bits.iter().map(|word| word.count_ones()).sum::<u32>() == 1
    }

    pub fn single_value(&self) -> Option<u32> {
        if self.single() { self.min() } else { None }
    }

    fn refine(&mut self, v: &Mask) -> Result<bool, ()> {
        let old = *self;
        for (word, limit) in self.bits.iter_mut().zip(v.bits) {
            *word &= limit;
        }
        if self.is_empty() {
            return Err(());
        }
        Ok(*self != old)
    }

    fn refine_first(&mut self) -> Result<bool, ()> {
        if self.is_empty() {
            return Err(());
        }
        if self.single() {
            return Ok(false);
        }
        let first = self.min().unwrap_or_default();
        *self = Self::of(&[first]);
        Ok(true)
    }
}

/// Decoded snd_pcm_hw_params fields the kernel reads or writes; the rest of the record is kept.
#[derive(Clone, Debug)]
pub struct HwParams {
    pub flags: u32,
    pub masks: [Mask; MASK_COUNT],
    pub intervals: [Interval; INTERVAL_COUNT],
    pub rmask: u32,
    pub cmask: u32,
    pub info: u32,
    pub msbits: u32,
    pub rate_num: u32,
    pub rate_den: u32,
    pub fifo_size: u64,
}

impl HwParams {
    pub fn decode(record: &[u8]) -> Self {
        Self {
            flags: get_u32(record, HW_FLAGS),
            masks: std::array::from_fn(|index| Mask::decode(record, HW_MASKS + index * MASK_BYTES)),
            intervals: std::array::from_fn(|index| {
                Interval::decode(record, HW_INTERVALS + index * INTERVAL_BYTES)
            }),
            rmask: get_u32(record, HW_RMASK),
            cmask: get_u32(record, HW_CMASK),
            info: get_u32(record, HW_INFO),
            msbits: get_u32(record, HW_MSBITS),
            rate_num: get_u32(record, HW_RATE_NUM),
            rate_den: get_u32(record, HW_RATE_DEN),
            fifo_size: get_u64(record, HW_FIFO_SIZE),
        }
    }

    pub fn encode(&self, record: &mut [u8]) {
        put_u32(record, HW_FLAGS, self.flags);
        for (index, mask) in self.masks.iter().enumerate() {
            mask.encode(record, HW_MASKS + index * MASK_BYTES);
        }
        for (index, interval) in self.intervals.iter().enumerate() {
            interval.encode(record, HW_INTERVALS + index * INTERVAL_BYTES);
        }
        put_u32(record, HW_RMASK, self.rmask);
        put_u32(record, HW_CMASK, self.cmask);
        put_u32(record, HW_INFO, self.info);
        put_u32(record, HW_MSBITS, self.msbits);
        put_u32(record, HW_RATE_NUM, self.rate_num);
        put_u32(record, HW_RATE_DEN, self.rate_den);
        put_u64(record, HW_FIFO_SIZE, self.fifo_size);
    }

    pub fn interval(&self, parameter: usize) -> &Interval {
        &self.intervals[parameter - FIRST_INTERVAL]
    }

    fn interval_mut(&mut self, parameter: usize) -> &mut Interval {
        &mut self.intervals[parameter - FIRST_INTERVAL]
    }
}

/// Driver capabilities as snd_pcm_hardware plus the optional rate list (snd_pcm_hw_rule_rate).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HwConstraints {
    pub access: Mask,
    pub formats: Mask,
    pub subformats: Mask,
    pub channels: Interval,
    pub rate: Interval,
    pub rate_list: Option<Vec<u32>>,
    pub period_bytes: Interval,
    pub periods: Interval,
    pub buffer_bytes: Interval,
    pub info: u32,
    pub fifo_size_bytes: u64,
    pub msbits: Option<u32>,
}

#[derive(Clone, Copy)]
enum RuleKind {
    Format,
    SampleBits,
    RateList,
    Mul(usize, usize),
    Div(usize, usize),
    MulDivK(usize, usize, u32),
    MulKDiv(usize, u32, usize),
}

#[derive(Clone, Copy)]
struct Rule {
    var: usize,
    kind: RuleKind,
    deps: [Option<usize>; 2],
}

const fn rule(var: usize, kind: RuleKind, first: usize, second: Option<usize>) -> Rule {
    Rule {
        var,
        kind,
        deps: [Some(first), second],
    }
}

/// snd_pcm_hw_constraints_init rules, in registration order, then the optional rate list rule.
fn rules(has_rate_list: bool) -> Vec<Rule> {
    use RuleKind::{Div, Format, Mul, MulDivK, MulKDiv, SampleBits};
    let usec = MICROSECONDS_PER_SECOND;
    let mut list = vec![
        rule(PARAM_FORMAT, Format, PARAM_SAMPLE_BITS, None),
        rule(
            PARAM_SAMPLE_BITS,
            SampleBits,
            PARAM_FORMAT,
            Some(PARAM_SAMPLE_BITS),
        ),
        rule(
            PARAM_SAMPLE_BITS,
            Div(PARAM_FRAME_BITS, PARAM_CHANNELS),
            PARAM_FRAME_BITS,
            Some(PARAM_CHANNELS),
        ),
        rule(
            PARAM_FRAME_BITS,
            Mul(PARAM_SAMPLE_BITS, PARAM_CHANNELS),
            PARAM_SAMPLE_BITS,
            Some(PARAM_CHANNELS),
        ),
        rule(
            PARAM_FRAME_BITS,
            MulKDiv(PARAM_PERIOD_BYTES, BITS_PER_BYTE, PARAM_PERIOD_SIZE),
            PARAM_PERIOD_BYTES,
            Some(PARAM_PERIOD_SIZE),
        ),
        rule(
            PARAM_FRAME_BITS,
            MulKDiv(PARAM_BUFFER_BYTES, BITS_PER_BYTE, PARAM_BUFFER_SIZE),
            PARAM_BUFFER_BYTES,
            Some(PARAM_BUFFER_SIZE),
        ),
        rule(
            PARAM_CHANNELS,
            Div(PARAM_FRAME_BITS, PARAM_SAMPLE_BITS),
            PARAM_FRAME_BITS,
            Some(PARAM_SAMPLE_BITS),
        ),
        rule(
            PARAM_RATE,
            MulKDiv(PARAM_PERIOD_SIZE, usec, PARAM_PERIOD_TIME),
            PARAM_PERIOD_SIZE,
            Some(PARAM_PERIOD_TIME),
        ),
        rule(
            PARAM_RATE,
            MulKDiv(PARAM_BUFFER_SIZE, usec, PARAM_BUFFER_TIME),
            PARAM_BUFFER_SIZE,
            Some(PARAM_BUFFER_TIME),
        ),
        rule(
            PARAM_PERIODS,
            Div(PARAM_BUFFER_SIZE, PARAM_PERIOD_SIZE),
            PARAM_BUFFER_SIZE,
            Some(PARAM_PERIOD_SIZE),
        ),
        rule(
            PARAM_PERIOD_SIZE,
            Div(PARAM_BUFFER_SIZE, PARAM_PERIODS),
            PARAM_BUFFER_SIZE,
            Some(PARAM_PERIODS),
        ),
        rule(
            PARAM_PERIOD_SIZE,
            MulKDiv(PARAM_PERIOD_BYTES, BITS_PER_BYTE, PARAM_FRAME_BITS),
            PARAM_PERIOD_BYTES,
            Some(PARAM_FRAME_BITS),
        ),
        rule(
            PARAM_PERIOD_SIZE,
            MulDivK(PARAM_PERIOD_TIME, PARAM_RATE, usec),
            PARAM_PERIOD_TIME,
            Some(PARAM_RATE),
        ),
        rule(
            PARAM_BUFFER_SIZE,
            Mul(PARAM_PERIOD_SIZE, PARAM_PERIODS),
            PARAM_PERIOD_SIZE,
            Some(PARAM_PERIODS),
        ),
        rule(
            PARAM_BUFFER_SIZE,
            MulKDiv(PARAM_BUFFER_BYTES, BITS_PER_BYTE, PARAM_FRAME_BITS),
            PARAM_BUFFER_BYTES,
            Some(PARAM_FRAME_BITS),
        ),
        rule(
            PARAM_BUFFER_SIZE,
            MulDivK(PARAM_BUFFER_TIME, PARAM_RATE, usec),
            PARAM_BUFFER_TIME,
            Some(PARAM_RATE),
        ),
        rule(
            PARAM_PERIOD_BYTES,
            MulDivK(PARAM_PERIOD_SIZE, PARAM_FRAME_BITS, BITS_PER_BYTE),
            PARAM_PERIOD_SIZE,
            Some(PARAM_FRAME_BITS),
        ),
        rule(
            PARAM_BUFFER_BYTES,
            MulDivK(PARAM_BUFFER_SIZE, PARAM_FRAME_BITS, BITS_PER_BYTE),
            PARAM_BUFFER_SIZE,
            Some(PARAM_FRAME_BITS),
        ),
        rule(
            PARAM_PERIOD_TIME,
            MulKDiv(PARAM_PERIOD_SIZE, usec, PARAM_RATE),
            PARAM_PERIOD_SIZE,
            Some(PARAM_RATE),
        ),
        rule(
            PARAM_BUFFER_TIME,
            MulKDiv(PARAM_BUFFER_SIZE, usec, PARAM_RATE),
            PARAM_BUFFER_SIZE,
            Some(PARAM_RATE),
        ),
    ];
    if has_rate_list {
        list.push(rule(PARAM_RATE, RuleKind::RateList, PARAM_RATE, None));
    }
    list
}

fn apply_rule(params: &mut HwParams, rule: &Rule, constraints: &HwConstraints) -> Result<bool, ()> {
    let interval = |params: &HwParams, parameter: usize| *params.interval(parameter);
    let computed = match rule.kind {
        RuleKind::Format => {
            let bits = interval(params, PARAM_SAMPLE_BITS);
            let mut allowed = Mask::ANY;
            for format in 0..=PCM_FORMAT_LAST {
                if !params.masks[PARAM_FORMAT].test(format) {
                    continue;
                }
                let Some((physical, _)) = format_widths(format) else {
                    continue;
                };
                if physical < bits.min || physical > bits.max {
                    allowed.bits[(format / WORD_BITS) as usize] &= !(1 << (format % WORD_BITS));
                }
            }
            return params.masks[PARAM_FORMAT].refine(&allowed);
        }
        RuleKind::SampleBits => {
            let mut range = Interval::integer_range(u32::MAX, 0);
            for format in 0..=PCM_FORMAT_LAST {
                if !params.masks[PARAM_FORMAT].test(format) {
                    continue;
                }
                if let Some((physical, _)) = format_widths(format) {
                    range.min = range.min.min(physical);
                    range.max = range.max.max(physical);
                }
            }
            range
        }
        RuleKind::RateList => {
            let current = interval(params, PARAM_RATE);
            let mut range = Interval::range(u32::MAX, 0);
            for rate in constraints.rate_list.iter().flatten() {
                if current.contains(*rate) {
                    range.min = range.min.min(*rate);
                    range.max = range.max.max(*rate);
                }
            }
            range
        }
        RuleKind::Mul(a, b) => interval_mul(&interval(params, a), &interval(params, b)),
        RuleKind::Div(a, b) => interval_div(&interval(params, a), &interval(params, b)),
        RuleKind::MulDivK(a, b, k) => {
            interval_muldivk(&interval(params, a), &interval(params, b), k)
        }
        RuleKind::MulKDiv(a, k, b) => {
            interval_mulkdiv(&interval(params, a), k, &interval(params, b))
        }
    };
    params.interval_mut(rule.var).refine(&computed)
}

fn parameter_bit(parameter: usize) -> u32 {
    1 << parameter
}

/// snd_pcm_hw_refine: constrain requested masks and intervals, then run the rule graph.
pub fn refine(params: &mut HwParams, constraints: &HwConstraints) -> Result<(), ()> {
    params.info = 0;
    params.fifo_size = 0;
    if params.rmask & parameter_bit(PARAM_SAMPLE_BITS) != 0 {
        params.msbits = 0;
    }
    if params.rmask & parameter_bit(PARAM_RATE) != 0 {
        params.rate_num = 0;
        params.rate_den = 0;
    }
    let mask_limits = [
        constraints.access,
        constraints.formats,
        constraints.subformats,
    ];
    for (index, limit) in mask_limits.iter().enumerate() {
        if params.masks[index].is_empty() {
            return Err(());
        }
        if params.rmask & parameter_bit(index) != 0 && params.masks[index].refine(limit)? {
            params.cmask |= parameter_bit(index);
        }
    }
    for parameter in FIRST_INTERVAL..=LAST_PARAM {
        if params.interval(parameter).empty {
            return Err(());
        }
        if params.rmask & parameter_bit(parameter) == 0 {
            continue;
        }
        let limit = interval_limit(parameter, constraints);
        if params.interval_mut(parameter).refine(&limit)? {
            params.cmask |= parameter_bit(parameter);
        }
    }
    let rules = rules(constraints.rate_list.is_some());
    let mut rule_stamps = vec![0u32; rules.len()];
    let mut value_stamps = [0u32; LAST_PARAM + 1];
    for (parameter, stamp) in value_stamps.iter_mut().enumerate() {
        *stamp = u32::from(params.rmask & parameter_bit(parameter) != 0);
    }
    let mut stamp = 2;
    loop {
        let mut again = false;
        for (index, rule) in rules.iter().enumerate() {
            let triggered = rule
                .deps
                .iter()
                .flatten()
                .any(|dependency| value_stamps[*dependency] > rule_stamps[index]);
            if !triggered {
                continue;
            }
            if apply_rule(params, rule, constraints)? {
                params.cmask |= parameter_bit(rule.var);
                value_stamps[rule.var] = stamp;
                again = true;
            }
            rule_stamps[index] = stamp;
            stamp += 1;
        }
        if !again {
            break;
        }
    }
    params.rmask = 0;
    Ok(())
}

/// Interval constraints of snd_pcm_hw_constraints_init and snd_pcm_hw_constraints_complete.
fn interval_limit(parameter: usize, constraints: &HwConstraints) -> Interval {
    match parameter {
        PARAM_SAMPLE_BITS | PARAM_FRAME_BITS | PARAM_PERIOD_SIZE => {
            Interval::integer_range(0, u32::MAX)
        }
        PARAM_CHANNELS => {
            let mut channels = constraints.channels;
            channels.integer = true;
            channels
        }
        PARAM_RATE => constraints.rate,
        PARAM_PERIOD_BYTES => constraints.period_bytes,
        PARAM_PERIODS => constraints.periods,
        PARAM_BUFFER_SIZE => Interval::integer_range(0, u32::MAX),
        PARAM_BUFFER_BYTES => {
            let mut bytes = constraints.buffer_bytes;
            bytes.integer = true;
            bytes
        }
        _ => Interval::ANY,
    }
}

/// snd_pcm_hw_param_first or last on one axis followed by a refine of what changed.
fn choose_one(
    params: &mut HwParams,
    parameter: usize,
    constraints: &HwConstraints,
) -> Result<(), ()> {
    let changed = if parameter < FIRST_INTERVAL {
        params.masks[parameter].refine_first()?
    } else if parameter == PARAM_BUFFER_SIZE {
        params.interval_mut(parameter).refine_last()?
    } else {
        params.interval_mut(parameter).refine_first()?
    };
    if changed {
        params.cmask |= parameter_bit(parameter);
        params.rmask |= parameter_bit(parameter);
    }
    if params.rmask != 0 {
        refine(params, constraints)?;
    }
    Ok(())
}

/// snd_pcm_hw_params_choose over CHOOSE_ORDER.
pub fn choose(params: &mut HwParams, constraints: &HwConstraints) -> Result<(), ()> {
    for parameter in CHOOSE_ORDER {
        choose_one(params, parameter, constraints)?;
    }
    Ok(())
}

/// The full HW_PARAMS refinement: every axis requested, refine, then choose.
pub fn refine_all_and_choose(params: &mut HwParams, constraints: &HwConstraints) -> Result<(), ()> {
    params.rmask = ALL_PARAMS;
    refine(params, constraints)?;
    choose(params, constraints)
}

/// fixup_unreferenced_params: msbits, rate_num/den, FIFO size and info for single axes.
pub fn fixup_unreferenced(params: &mut HwParams, constraints: &HwConstraints) {
    let single_format = params.masks[PARAM_FORMAT].single_value();
    if params.msbits == 0 {
        let sample_bits = params.interval(PARAM_SAMPLE_BITS);
        if sample_bits.single() {
            params.msbits = sample_bits.value();
        }
        if let Some((_, width)) = single_format.and_then(format_widths) {
            params.msbits = constraints.msbits.unwrap_or(width);
        }
    }
    if params.rate_den == 0 && params.interval(PARAM_RATE).single() {
        params.rate_num = params.interval(PARAM_RATE).value();
        params.rate_den = 1;
    }
    let channels = *params.interval(PARAM_CHANNELS);
    if params.fifo_size == 0 && channels.single() {
        if let Some((physical, _)) = single_format.and_then(format_widths) {
            let frame_bytes = u64::from(physical / BITS_PER_BYTE * channels.value());
            params.fifo_size =
                if constraints.info & PCM_INFO_FIFO_IN_FRAMES != 0 || frame_bytes == 0 {
                    constraints.fifo_size_bytes
                } else {
                    constraints.fifo_size_bytes / frame_bytes
                };
        }
    }
    if params.info == 0 {
        params.info = constraints.info & !(PCM_INFO_FIFO_IN_FRAMES | PCM_INFO_DRAIN_TRIGGER);
        if constraints.info & PCM_INFO_MMAP == 0 {
            params.info &= !(PCM_INFO_MMAP | PCM_INFO_MMAP_VALID);
        }
    }
}
