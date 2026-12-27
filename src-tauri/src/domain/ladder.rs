//! T179–T184 — working out a ladder of qualities for a particular source.
//!
//! **Every rule here is carried over from `.claude/skills/vrcast-convert/scripts/plan-ladder.sh`
//! without changing the arithmetic** (constitution, principle VI). Each was bought with a
//! measurement or a mistake in this project, and reinventing one repeats it. Changing any
//! of them takes a new measurement, not an argument.
//!
//! **What this is and is not.** It is the fast path: a probe measures how many bits the
//! material asks for, and the rungs follow from that. It is an approximation, and the
//! project knows where it misses — `measure-ladder.sh` finds the real saturation point by
//! measuring VMAF over a grid of bitrates and resolutions, takes half an hour, and is the
//! policy for every film. This decides where to start from, not what the answer is.
//!
//! **On the variety of material.** Frame rate is not a special case here and needs none:
//! it goes into the compatibility level by way of macroblocks per second, and into the bit
//! density by way of pixels per second, so 48- and 60-frame material is placed by the same
//! rules that place 24. Animation is not a special case either — the probe encodes the
//! actual material, and flat drawings ask for fewer bits than dense live action all by
//! themselves. Stereoscopic video **is** recognised, and only to be reported: the numbers
//! for it would need a measurement, and there has not been one.

use serde::{Deserialize, Serialize};

/// How far apart the rungs are, going down from the top.
///
/// A step of roughly 1.8×. Closer together and the rungs are indistinguishable duplicates;
/// further apart and a hole opens for a weak connection to fall into.
const MULTIPLIERS: [f64; 4] = [1.0, 0.55, 0.3, 0.17];

/// A megabit per second, in bits.
///
/// **The unit the whole of this works in, and that is load bearing.** `plan-ladder.sh`
/// counts in whole megabits from beginning to end — the source's bitrate (`S=$(( SBPS /
/// 1000000 ))`), the anchor (`ANCHOR=$(( psum / pn / 1000000 ))`), its floor (`ANCHOR < 1`
/// means below one **megabit**), and every rung (`max(1, int(round(a*m)))`).
///
/// Ported into bits per second it all still compiles and every number comes out wrong. The
/// floor of one becomes one bit rather than one megabit, so a ladder can be planned with a
/// rung of 238 kbit/s. The rungs stop landing on whole megabits, so they no longer coincide
/// with the grid every VMAF measurement this project owns was taken on. And the collapsing
/// of duplicates stops happening, because at bit precision two multipliers never meet — so
/// light material, which the rule says needs one file and no ladder, gets four.
pub(crate) const MBIT: u64 = 1_000_000;

/// The bit density below which a rung's resolution is worth lowering.
///
/// **0.05 and not 0.10**, and that is a measurement rather than a preference. The old
/// target lowered resolution twice as eagerly as it should: at 22 Mbit/s it gave 1604
/// where full 2160 measured better by 0.32 VMAF, and at 8 Mbit/s it would have given 810 —
/// the worst of everything tried, 4.75 VMAF below the best.
pub const TARGET_DENSITY: f64 = 0.05;

/// How much more a source in a heavier codec is worth in H.264 terms.
///
/// H.264 needs more bits for the same picture, so a cap taken from an HEVC source's
/// bitrate would cut the ladder off far below where the detail actually runs out.
///
/// ⚠ **Shares its numeric value with [`UPSCALE_HEADROOM`] below by coincidence only** —
/// found by an independent QA audit (round 3, T557, 2026-09-08). The two constants come
/// from unrelated domains (codec bitrate equivalence vs. upscale detection) and are not
/// meant to move together. A search-and-replace on `1.6` that touches this constant
/// without meaning to is the exact mistake this comment exists to catch.
const HEVC_TO_H264: f64 = 1.6;

/// How far above an upscaled source's native height there is anything left to encode.
///
/// Measured on 2026-08-07 on material upscaled from 1080 to 2160: the best height by VMAF
/// settled at 1728 and **stayed there** at 4, 8 and 14 Mbit/s, while the density formula
/// was calling for 2160 and 1936. 1728/1080 is 1.6.
///
/// ⚠ **Shares its numeric value with [`HEVC_TO_H264`] above by coincidence only** — found
/// by an independent QA audit (round 3, T557, 2026-09-08). The two constants come from
/// unrelated domains (upscale detection vs. codec bitrate equivalence) and are not meant
/// to move together. A search-and-replace on `1.6` that touches this constant without
/// meaning to is the exact mistake this comment exists to catch.
pub const UPSCALE_HEADROOM: f64 = 1.6;

/// How the two eyes of a stereoscopic frame are laid out.
///
/// Recognised so that it can be **said**, not so that it can change the arithmetic. A
/// side-by-side frame is 3840 wide and holds 1920 per eye, and a person told "3840×1080"
/// has been told something true and useless. Whether the density rule ought to differ for
/// two nearly identical halves is a fair question and an unanswered one — there has been
/// no measurement, and principle VI does not allow guessing at one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// One picture.
    Flat,
    /// Two pictures side by side.
    SideBySide,
    /// One above the other.
    OverUnder,
}

impl Layout {
    /// The size of one eye's picture.
    pub fn per_eye(&self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Flat => (width, height),
            Self::SideBySide => (width / 2, height),
            Self::OverUnder => (width, height / 2),
        }
    }
}

/// How the layout was arrived at.
///
/// Told apart because they are worth different amounts. A file that says what it is has
/// been told; proportions are a guess, and a guess shown as knowledge is how a person ends
/// up correcting something that was right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutSource {
    /// The file says so.
    Declared,
    /// Worked out from the shape of the frame.
    Guessed,
}

/// What was worked out about the shape of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub layout: Layout,
    pub from: LayoutSource,
}

/// Recognise a stereoscopic frame by its proportions.
///
/// Only when the file itself says nothing. The proportions of a flat picture run from
/// about 1.3:1 to about 2.4:1; twice that, or half of it, is not a shape any flat film is
/// made in.
///
/// A guess and marked as one. A very wide flat panorama exists, and so does 3D material
/// cropped to an unusual size; the person is shown what was decided and can say otherwise.
pub fn guess_shape(width: u32, height: u32, declared: Option<Layout>) -> Shape {
    if let Some(layout) = declared {
        return Shape {
            layout,
            from: LayoutSource::Declared,
        };
    }
    if height == 0 || width == 0 {
        return Shape {
            layout: Layout::Flat,
            from: LayoutSource::Guessed,
        };
    }
    let ratio = f64::from(width) / f64::from(height);
    let layout = if ratio >= 2.6 {
        Layout::SideBySide
    } else if ratio <= 1.15 {
        Layout::OverUnder
    } else {
        Layout::Flat
    };
    Shape {
        layout,
        from: LayoutSource::Guessed,
    }
}

/// Why a rung looks the way it does.
///
/// Codes and numbers, never a sentence: the wordings live in the interface's catalogues
/// (T131), and a phrase built here would be stuck in whichever language it was written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The top rung: this is where the material stopped asking for more.
    ProbedAnchor,
    /// The top was cut down to the source's own bitrate.
    CappedBySource,
    /// The top was cut down to what is left above an upscale.
    CappedByUpscale,
    /// A step down from the one above.
    StepDown,
    /// The material could not be measured, so the old constant was used instead.
    FallbackConstant,
    /// The resolution was lowered because the bits per pixel had fallen too low.
    LoweredForDensity,
    /// The resolution was left alone: the density is sound.
    FullResolution,
    /// The material is too light for a ladder at all.
    SingleRungOnly,
    /// The height is the one that scored best at this bitrate when the material was
    /// measured — not the one the density formula guessed at.
    ///
    /// The two disagree on real films. On mandoup the formula dropped 22 Mbit/s to a
    /// height of 1604 and the measurement said the full 2160 was better.
    MeasuredOptimum,
    /// The measurement behind this rung was taken on another file (FR-146).
    BorrowedMeasurement,
    /// Put in to break a fall the other rungs left too steep (T389).
    FilledAGap,
    /// A person typed a new bitrate for this rung by hand (T523).
    ///
    /// **Why this exists instead of carrying the old reasons forward.** Editing the
    /// bitrate leaves every reason that produced the rung's *previous* numbers false: a
    /// screen that kept showing "the top of the ladder" or "the density held" after the
    /// person had just overridden the number those sentences were about would be showing
    /// them a lie, and `{height}`/`{width}` filled in from the recomputed rung would not
    /// even match what the sentence was originally about. A rung this reason is on has
    /// left the ground every other reason stands on — it is no longer where the probe, the
    /// measurement or the formula put it, only where a person moved it — and the honest
    /// thing to say is exactly that, not a stale story about where it used to be.
    EditedByHand,
}

/// What is known about how good this rung actually looks.
///
/// **In hundredths of a point rather than as a fraction.** Two rungs have to be
/// comparable for equality — they are stored, read back and compared — and a fraction
/// is the one kind of number that cannot be. Nothing downstream wants more precision
/// than this: libvmaf reports three decimals and the difference a person can see at all
/// is about six whole points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Quality {
    /// Measured on this material.
    MeasuredHere { vmaf_x100: u32 },
    /// Measured on another file and lent to this one.
    Borrowed { vmaf_x100: u32 },
    /// Not measured at all: this rung came out of the formula, which is a guess (R-21).
    NotMeasured,
}

impl Quality {
    /// The score, when there is one.
    pub fn vmaf(&self) -> Option<f64> {
        match self {
            Self::MeasuredHere { vmaf_x100 } | Self::Borrowed { vmaf_x100 } => {
                Some(f64::from(*vmaf_x100) / 100.0)
            }
            Self::NotMeasured => None,
        }
    }

    /// Whether a ladder may be built on this.
    ///
    /// A borrowed measurement counts: the next episode of a season is the same source,
    /// and the alternative is half an hour of somebody's machine per episode. What must
    /// not happen is building on the formula and calling it measured.
    pub fn is_enough_to_build_on(&self) -> bool {
        !matches!(self, Self::NotMeasured)
    }

    fn from_vmaf(vmaf: f64, borrowed: bool) -> Self {
        let vmaf_x100 = (vmaf.max(0.0) * 100.0).round() as u32;
        if borrowed {
            Self::Borrowed { vmaf_x100 }
        } else {
            Self::MeasuredHere { vmaf_x100 }
        }
    }
}

/// One rung of a ladder (data model, section 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rung {
    pub index: usize,
    pub bitrate_bps: u64,
    /// The ceiling on peaks.
    pub maxrate_bps: u64,
    /// **Roughly equal to the ceiling.** A larger buffer lets a surge through above the
    /// ceiling, and that is what froze viewers: it used to be ceiling 45 with buffer 60,
    /// and the peaks came out at 54.
    pub bufsize_bps: u64,
    pub width: u32,
    pub height: u32,
    /// The **actual** level of this variant, by both limits.
    pub level: String,
    /// Why it is as it is, for the interface to put into words.
    pub reasons: Vec<Reason>,
    /// What is known about how good it looks, and where that knowledge came from.
    ///
    /// A rung out of the formula says `NotMeasured` and means it: the formula is a
    /// guess, it misses in both directions on real films, and a guess shown as a
    /// measurement is worse than no number at all (FR-145).
    #[serde(default = "Quality::not_measured")]
    pub quality: Quality,
}

impl Quality {
    fn not_measured() -> Self {
        Self::NotMeasured
    }
}

/// What is known about the source before the rungs are worked out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SourceFacts {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// The source's own average bitrate.
    pub bitrate_bps: u64,
    /// Whether the source is in a codec that carries more picture per bit than H.264.
    pub heavier_codec: bool,
    /// The height the material really has, when it was upscaled to its present size.
    ///
    /// Told by the person, not worked out. A round trip through a lower resolution gives no
    /// steady break on such material — 48 to 56 dB at every height — and the threshold
    /// would have to be fitted to each file. Whoever has the file knows; the measurement
    /// does not.
    pub native_height: Option<u32>,
}

/// A ladder, as planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub rungs: Vec<Rung>,
    /// What the shape of the picture turned out to be.
    pub shape: Shape,
    /// The top of the ladder, in bits per second — always a whole number of megabits.
    pub anchor_bps: u64,
}

/// Why no ladder can be planned at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Refusal {
    /// The source does not amount to a whole megabit per second.
    ///
    /// `plan-ladder.sh` line 70 stops here — `не удалось измерить битрейт источника` — and
    /// stopping is the right answer rather than a formality. Everything downstream counts
    /// in whole megabits, so such a source gives a cap of zero, and a cap of zero is
    /// indistinguishable from "no cap at all": the ladder would be planned as if the source
    /// were unlimited, and every rung would stand above it. A file with 0.9 Mbit/s of
    /// detail in it does not want a ladder; it wants to be served as it is.
    SourceBitrateTooLow { bitrate_bps: u64 },
}

/// A file with less than this in it does not want a ladder; it wants to be served as it is.
///
/// ⚠ **Written out, having been an accident.** Until 2026-09-05 the refusal was spelled
/// `source_cap_mbps(source) == 0` — true only because the cap truncated its input to whole
/// megabits first. The moment that truncation was corrected the refusal stopped firing for
/// HEVC sources between 0.625 and 1 Mbit/s, silently, and they began receiving a one-rung
/// ladder instead of being sent away. A rule that holds because of how a neighbouring
/// calculation rounds is not a rule; it is a coincidence waiting for somebody to fix the
/// neighbour.
const LADDER_FLOOR_BPS: u64 = MBIT;

/// Whether there is enough in the source to be worth a ladder at all.
pub fn worth_a_ladder(source: &SourceFacts) -> bool {
    source.bitrate_bps >= LADDER_FLOOR_BPS
}

/// What the source allows the top of a ladder to be, in whole megabits per second.
///
/// **The script's own arithmetic, and it changed on 2026-09-05.** `convert.sh` used to
/// truncate to whole megabits *before* applying the heavier-codec allowance and again after,
/// so a 7.842 Mbit/s HEVC master became 7, then `7 * 16 / 10` = 11 — where the source is
/// really worth 12.5. Twelve per cent of the allowance thrown away by rounding, on every
/// master whose bitrate is not a whole number of megabits, which is nearly all of them.
///
/// It now truncates once, at the end, and this carries that over (principle VI: the formulas
/// come from the scripts unchanged). The cap still lands on the whole-megabit grid the rungs
/// and the measurements live on — that was the reason given for the old rounding, and it
/// survives; what does not survive is rounding the *input* as well.
///
/// **No floor of one here.** `convert.sh` clamps its result up to 1 because it must hand the
/// encoder a bitrate to work with. A cap is not a target: zero means "less than a megabit
/// survives the allowance", and [`worth_a_ladder`] — not this — decides what to do about it.
/// Porting the clamp would delete that decision without anybody noticing.
///
/// **Shares [`HEVC_TO_H264`] with [`validate`], and that used to not be true.** Found by an
/// independent QA audit (round 4, T558, 2026-09-08): this used to spell out its own copy of
/// the allowance as the bare literal `kbit * 16 / 10`, while `validate` computed the same
/// 60 % from the named constant — two unlinked places implementing one rule, exactly the
/// shape of mistake principle VI exists to catch (a future recalibration of the constant
/// would have silently stopped moving this cap). Verified equivalent for every whole-kbit
/// input from 0 to 300,000 (far past any real source bitrate) before the switch: integer
/// `kbit * 16 / 10` and `(kbit as f64 * HEVC_TO_H264) as u64` never disagree in that range.
pub fn source_cap_mbps(source: &SourceFacts) -> u64 {
    let kbit = source.bitrate_bps / 1000;
    let capped_kbit = if source.heavier_codec {
        (kbit as f64 * HEVC_TO_H264) as u64
    } else {
        kbit
    };
    capped_kbit / 1000
}

/// The constant the ladder used before the probe existed, in megabits per second.
///
/// Still the fallback when the probe cannot run. A ladder built on it is worse than one
/// built on a measurement and far better than none.
pub const FALLBACK_MBPS: u64 = 35;

/// The top of the ladder: where the material stopped asking for more, brought inside what
/// the source allows.
///
/// `measured_bps` is what the probe found, or `None` when it could not run. Both paths are
/// here, in the rules, rather than in the layer that runs ffmpeg: the fallback is a rule —
/// **the constant capped by what the source allows**, and that cap carries the heavier-codec
/// allowance with it. Left in the probe, it took the source's own bitrate instead and cut
/// every ladder over an HEVC master by a third.
fn top_rung(measured_bps: Option<u64>, source: &SourceFacts) -> (u64, Vec<Reason>) {
    // Never zero: [`plan`] refuses before this is reached, which is what makes the cap safe
    // to apply unconditionally — exactly as the script's line 128 is safe because its line
    // 70 has already stopped.
    let cap = source_cap_mbps(source);

    let Some(measured_bps) = measured_bps else {
        // `ANCHOR=$(( SCAP < 35 ? SCAP : 35 ))` — the constant, held down by the cap.
        return (cap.clamp(1, FALLBACK_MBPS), vec![Reason::FallbackConstant]);
    };

    let mut reasons = vec![Reason::ProbedAnchor];
    // Whole megabits, as the probe's own line does it. Truncated, not rounded.
    let mut top = (measured_bps / MBIT).max(1);
    if top > cap {
        top = cap;
        reasons.push(Reason::CappedBySource);
    }
    (top.max(1), reasons)
}

/// The rungs, in whole megabits per second, going down from the top.
///
/// Rungs that come out the same are folded together, and that folding is a rule rather than
/// tidiness: on light material the multipliers land on the same whole megabit, and the
/// ladder shrinks to two rungs or to one. One rung is the script's signal that this material
/// does not want a ladder at all — `# ВНИМАНИЕ: источник слабый → одна ступень, ABR-лесенка
/// не нужна`.
///
/// The floor is **one megabit**, not one of anything smaller. Below that there is no
/// quality worth serving, and the ladder would be planning rungs no measurement this project
/// owns has ever looked at.
///
/// **T522, rule (2), owner's decision 2026-09-08: near-duplicates fold too, not only exact
/// ones — but only when folding cannot open a hole `step_is_allowable` would already refuse.**
/// The literal reading of the rule — collapse any neighbour within 2 Mbit/s of the one kept
/// before it, no further check — was rejected: at an anchor of 4 the raw steps are
/// `[4, 2, 1]`; 2 and 1 are 1 Mbit/s apart, so the literal rule drops the 1 and leaves
/// `[4, 2]`... except it also drops the 2 first (4 and 2 are exactly 2 Mbit/s apart), which
/// leaves `[4, 1]` — a step of 4×, a hole `step_is_allowable` exists to refuse. A fixed list
/// of anchors to exempt was rejected too: it protects the anchors somebody happened to try
/// and nothing else, which is exactly the kind of guard this file's own history (see
/// [`step_is_allowable`]'s doc comment) says not to write.
///
/// So folding needs a second look before it happens: not just "is this candidate close to
/// the rung I'm keeping", but "if I drop this candidate, is the rung I'm keeping still an
/// allowable step from whatever comes after it". That is the raw, un-deduplicated list one
/// step ahead — the fold only ever removes the *middle* of three, never leaves a kept rung
/// facing a neighbour nobody checked.
fn steps_from(top_mbps: u64) -> Vec<u64> {
    // **Halves go to the even number, not away from zero.** The rungs have always been
    // produced by Python's `round`, which breaks a tie towards even; Rust's `round` breaks
    // it away from zero. They disagree on eight anchors between 1 and 100 — and one of them
    // is 35, the constant this falls back on, where the script gives a rung of 10 and
    // away-from-zero gives 11. Ten is a point this project has measured and named files
    // after; eleven is not.
    //
    // Computed for every multiplier up front, deliberately without deduplication yet — the
    // fold below needs to see the whole raw sequence to look one step past its candidate.
    let raw: Vec<u64> = MULTIPLIERS
        .iter()
        .map(|m| ((top_mbps as f64 * m).round_ties_even() as u64).max(1))
        .collect();

    let mut out: Vec<u64> = vec![raw[0]];
    let mut i = 1;
    while i < raw.len() {
        let candidate = raw[i];
        let kept = *out.last().unwrap();

        // An exact match is the old rule and always folds, unconditionally: two identical
        // numbers cannot open any new hole, whatever their neighbours are.
        if candidate == kept {
            i += 1;
            continue;
        }

        // Within 2 Mbit/s is "close" — but close is not enough on its own. The danger is
        // not the pair (kept, candidate); it is the pair that would be left behind, (kept,
        // whatever follows candidate), once candidate is gone. At anchor 5 the raw steps
        // are `[5, 3, 2, 1]`: 5 and 3 are 2 Mbit/s apart, within the limit, but dropping the
        // 3 would leave 5 facing 2 — a step of 2.5×, past `MAX_STEP` and exactly the hole
        // `step_is_allowable` exists to refuse. So the fold is only safe once that next
        // neighbour has been checked, not merely the gap that triggered the question.
        if kept - candidate <= 2 {
            let collapse_is_safe = match raw.get(i + 1) {
                // Nothing follows the candidate — folding it away shortens the list from
                // the end and touches no other neighbour. Whatever gap already sits before
                // `kept` is untouched by this fold, so there is nothing left to check.
                None => true,
                Some(&next) => step_is_allowable(kept * MBIT, next * MBIT),
            };
            if collapse_is_safe {
                i += 1;
                continue;
            }
        }

        out.push(candidate);
        i += 1;
    }
    out
}

/// How many bits fall on each pixel of each frame.
pub fn density(bitrate_bps: u64, width: u32, height: u32, fps: u32) -> f64 {
    let pixels = f64::from(width) * f64::from(height) * f64::from(fps.max(1));
    if pixels <= 0.0 {
        return 0.0;
    }
    bitrate_bps as f64 / pixels
}

/// The heights a person knows a picture by (T700): «1080p», «720p» — never «1060p».
const STANDARD_HEIGHTS: [u32; 9] = [2160, 1440, 1080, 720, 540, 480, 360, 240, 144];

/// The standard size nearest to a height the density asked for (T700).
///
/// The density formula answers with any number — 1060 for a 1080p film at 3 Mbit/s, a
/// 1884×1060 rung nobody would recognise. The answer is moved to the nearest standard size
/// (nearest by ratio, so 1060 goes to 1080 and 800 to 720), never above the source's own.
/// A frame that is not 16:9 is sized by the class of its width — a 1920×800 film at the
/// «720p» class is 1280×532 — so its width is the standard one.
fn standard_height(wanted: u32, source: &SourceFacts) -> u32 {
    let full = source.height;
    if full == 0 || source.width == 0 || wanted == 0 {
        return wanted.max(2) - wanted.max(2) % 2;
    }
    // Heights in the «class» of a 16:9 frame of the same width, and back.
    let class_per_height = f64::from(source.width) * 9.0 / 16.0 / f64::from(full);
    let class_of_wanted = f64::from(wanted) * class_per_height;
    let class_of_full = f64::from(full) * class_per_height;
    let nearest = STANDARD_HEIGHTS
        .iter()
        .map(|&c| f64::from(c))
        .min_by(|a, b| {
            let off = |c: f64| (c / class_of_wanted).ln().abs();
            off(*a).total_cmp(&off(*b))
        })
        .unwrap_or(class_of_wanted);
    if nearest >= class_of_full {
        return full;
    }
    let height = (nearest / class_per_height).round() as u32;
    (height - height % 2).clamp(2, full)
}

/// The height a rung is worth encoding at.
///
/// Lowered only when the density has fallen below the target, and only as far as brings it
/// back to about the target. Heights stay even: an odd one is not a size the encoder will
/// take.
///
/// The ceiling from an upscale is applied afterwards and separately: above it the picture
/// is interpolation, and bits spent there buy nothing at any density.
fn height_for(bitrate_bps: u64, source: &SourceFacts) -> (u32, Vec<Reason>) {
    let mut reasons = Vec::new();
    let full = source.height;
    let mut height = full;

    let d = density(bitrate_bps, source.width, source.height, source.fps);
    if d < TARGET_DENSITY && d > 0.0 {
        let lowered = (f64::from(full) * (d / TARGET_DENSITY).sqrt()) as u32;
        height = standard_height(lowered, source);
        if height < full {
            reasons.push(Reason::LoweredForDensity);
        }
    }

    if let Some(native) = source.native_height {
        let ceiling = {
            let c = (f64::from(native) * UPSCALE_HEADROOM) as u32;
            (c - (c % 2)).min(full)
        };
        if height > ceiling {
            height = ceiling;
            reasons.push(Reason::CappedByUpscale);
        }
    }

    if height >= full {
        height = full;
        if reasons.is_empty() {
            reasons.push(Reason::FullResolution);
        }
    }
    (height.max(2), reasons)
}

/// The width that goes with a height, keeping the picture's proportions.
///
/// Even, and worked out from the source's own proportions. That is what carries a
/// stereoscopic frame through unharmed: both eyes are scaled together, and neither the
/// split nor the geometry moves.
pub fn width_for(height: u32, source: &SourceFacts) -> u32 {
    if source.height == 0 {
        return source.width;
    }
    let w = (u64::from(source.width) * u64::from(height) / u64::from(source.height)) as u32;
    w - (w % 2)
}

/// Work out a ladder.
///
/// `measured_bps` is what the complexity probe found, or `None` when it could not run.
///
/// Refuses on a source that does not reach a whole megabit — see [`Refusal`]. That refusal
/// is what lets everything below treat the cap as a real number instead of a maybe.
pub fn plan(
    measured_bps: Option<u64>,
    source: &SourceFacts,
    declared: Option<Layout>,
) -> Result<Plan, Refusal> {
    if !worth_a_ladder(source) {
        return Err(Refusal::SourceBitrateTooLow {
            bitrate_bps: source.bitrate_bps,
        });
    }
    let shape = guess_shape(source.width, source.height, declared);
    let (top_mbps, top_reasons) = top_rung(measured_bps, source);
    let steps = steps_from(top_mbps);
    let single = steps.len() == 1;

    let rungs = steps
        .into_iter()
        .map(|mbps| mbps * MBIT)
        .enumerate()
        .map(|(index, bitrate_bps)| {
            let (height, mut reasons) = height_for(bitrate_bps, source);

            if index == 0 {
                let mut first = top_reasons.clone();
                first.append(&mut reasons);
                reasons = first;
                if single {
                    reasons.push(Reason::SingleRungOnly);
                }
            } else {
                reasons.insert(0, Reason::StepDown);
            }

            build_rung(
                index,
                bitrate_bps,
                height,
                source,
                reasons,
                Quality::NotMeasured,
            )
        })
        .collect();

    Ok(Plan {
        rungs,
        shape,
        anchor_bps: top_mbps * MBIT,
    })
}

/// Put one rung together.
///
/// **One place, used by both ways of arriving at a ladder.** The geometry — the width
/// that keeps the aspect, the ceiling, the buffer, the compatibility level — is the same
/// whether the numbers came from the formula or from a measurement, and two copies of it
/// would drift apart exactly where it is hardest to notice.
fn build_rung(
    index: usize,
    bitrate_bps: u64,
    height: u32,
    source: &SourceFacts,
    reasons: Vec<Reason>,
    quality: Quality,
) -> Rung {
    let width = width_for(height, source);
    let (maxrate_bps, bufsize_bps) = peak_control(bitrate_bps);
    Rung {
        index,
        bitrate_bps,
        maxrate_bps,
        bufsize_bps,
        width,
        height,
        // The **actual** level of this variant. A fixed one — 5.2 was what the scripts
        // used to write — cuts the lowest rung off from weak devices, that is, from
        // exactly the people a ladder is built for.
        level: super::convert_plan::h264_level(width, height, source.fps).to_owned(),
        reasons,
        quality,
    }
}

/// Rebuild one rung from a bitrate a person just typed in (T523).
///
/// **What edited it wrong before this existed.** A screen changing one rung's bitrate had
/// nowhere to send the new number but back into the old `Rung` unchanged apart from that
/// one field — so `maxrate_bps`/`bufsize_bps` stayed the ceiling and buffer worked out for
/// the *old* bitrate (a cut from 15 Mbit/s to 3 kept a ceiling near 18, which is no ceiling
/// at all at 3, FR-025), and `height`/`width` stayed whatever the old bitrate's density had
/// earned, so a rung retyped down to 3 Mbit/s went on being encoded at 2160p. Both numbers
/// come from the bitrate; changing the bitrate and not the numbers it decides is the bug.
///
/// **Everything here is [`build_rung`], the same function [`plan`] and
/// [`from_measurement`] use** — [`height_for`] decides the height fresh, exactly as it
/// would for a rung the formula was planning from scratch, and [`build_rung`] works the
/// width, the ceiling and the buffer out from that. Nothing about a hand-edited rung is
/// special to the arithmetic; only its reason is.
///
/// The reason is always [`Reason::EditedByHand`], and only that — see its own doc comment
/// for why replacing rather than keeping the old reasons is the honest choice here.
pub fn recompute_rung(index: usize, bitrate_bps: u64, source: &SourceFacts) -> Rung {
    let (height, _) = height_for(bitrate_bps, source);
    build_rung(
        index,
        bitrate_bps,
        height,
        source,
        vec![Reason::EditedByHand],
        Quality::NotMeasured,
    )
}

/// Turn what the measurement chose into a ladder.
///
/// **The height comes from the measurement, not from the density formula.** That is the
/// whole point of measuring: the two disagree on real material, and where they disagree
/// the measurement is right by construction — it looked, and the formula guessed.
pub fn from_measurement(
    chosen: &[super::measured_ladder::Chosen],
    source: &SourceFacts,
    declared: Option<Layout>,
    borrowed: bool,
) -> Result<Plan, Refusal> {
    if !worth_a_ladder(source) {
        return Err(Refusal::SourceBitrateTooLow {
            bitrate_bps: source.bitrate_bps,
        });
    }

    // **Brought inside what this film can hold** (T432). A measurement lent from a 60 Mbit/s
    // master can top out at 22, and the film borrowing it may itself hold 15. Asking the
    // encoder for 22 out of a 15 Mbit/s source spends an hour making a file no better than
    // the source and larger than it.
    //
    // Until now this was caught only by the `RungAboveSource` objection — raised *after* the
    // plan was built, which is the application complaining about a ladder it had just
    // proposed. A rung that cannot be built should not be offered.
    //
    // The cap is `source_cap_mbps`, the same one the top of a formula ladder is held to, and
    // for the same reason: it carries the allowance for a heavier codec, so a loan onto an
    // HEVC source is not trimmed for being denser than H.264.
    let cap = source_cap_mbps(source);
    let kept: Vec<super::measured_ladder::Chosen> = chosen
        .iter()
        .filter(|rung| rung.bitrate_mbps <= cap)
        .copied()
        .collect();
    // Nothing fits. An empty ladder is not a ladder, and handing one back as a success would
    // send somebody to the build screen with nothing to build — so the loan is refused with
    // the reason the source gives, the same one an unmeasurable source gets.
    if kept.is_empty() {
        return Err(Refusal::SourceBitrateTooLow {
            bitrate_bps: source.bitrate_bps,
        });
    }
    let chosen = &kept[..];

    let single = chosen.len() == 1;
    let rungs = chosen
        .iter()
        .enumerate()
        .map(|(index, rung)| {
            let mut reasons = vec![Reason::MeasuredOptimum];
            if index > 0 {
                reasons.insert(0, Reason::StepDown);
            }
            if single {
                reasons.push(Reason::SingleRungOnly);
            }
            if borrowed {
                reasons.push(Reason::BorrowedMeasurement);
            }
            // Said before the others, because it is why this rung exists at all: the rest
            // answer "what is this bitrate worth", and this one answers "what stops the drop
            // from being too far".
            if rung.filled_a_gap {
                reasons.insert(0, Reason::FilledAGap);
            }
            build_rung(
                index,
                rung.bitrate_mbps * MBIT,
                rung.height,
                source,
                reasons,
                Quality::from_vmaf(rung.vmaf, borrowed),
            )
        })
        .collect::<Vec<_>>();

    let anchor_bps = rungs.first().map(|r| r.bitrate_bps).unwrap_or(0);
    Ok(Plan {
        rungs,
        shape: guess_shape(source.width, source.height, declared),
        anchor_bps,
    })
}

/// Why a ladder must not be built yet (T240, FR-141).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotBuildable {
    /// There is no ladder at all.
    NoRungs,
    /// These rungs rest on the formula rather than on a measurement.
    RungsNotMeasured { indexes: Vec<usize> },
}

/// Whether this ladder may be built.
///
/// **Kept apart from [`validate`] on purpose.** That answers whether a ladder is sound —
/// whether its steps are spaced, whether a rung stands above the source, whether the
/// buffer will let peaks through. This answers a different question: whether anyone has
/// actually looked at what these rungs are worth on this film. A ladder can be perfectly
/// sound and still be a guess, and a guess is what building it would make permanent —
/// hours of encoding, gigabytes on a server, and rungs nobody can defend.
///
/// A rung a person edited by hand leaves the measured grid and stops being measured. That
/// is not an obstruction: it is the truth about that rung, and re-measuring one point is
/// minutes rather than the half hour a whole grid costs.
pub fn buildable(rungs: &[Rung]) -> Result<(), NotBuildable> {
    if rungs.is_empty() {
        return Err(NotBuildable::NoRungs);
    }
    let indexes: Vec<usize> = rungs
        .iter()
        .filter(|r| !r.quality.is_enough_to_build_on())
        .map(|r| r.index)
        .collect();
    if indexes.is_empty() {
        Ok(())
    } else {
        Err(NotBuildable::RungsNotMeasured { indexes })
    }
}

/// The point of the measured grid a rung is: its bitrate in whole megabits at its height
/// (T680). `None` for a bitrate that is not a whole number of megabits — no point of any grid
/// is, and measuring the nearest one would pass off one rung's score as another's. Every rung
/// this application makes, the editor's included, is whole megabits.
pub fn cell_of(rung: &Rung) -> Option<super::measure_grid::Cell> {
    (rung.bitrate_bps > 0 && rung.bitrate_bps.is_multiple_of(MBIT)).then_some(
        super::measure_grid::Cell {
            bitrate_mbps: rung.bitrate_bps / MBIT,
            height: rung.height,
        },
    )
}

/// The points that still have to be measured before these rungs can be built (T680): one per
/// rung that is not measured, once each, in the order of the rungs. A rung that is not whole
/// megabits has none and stays unmeasured ([`cell_of`]).
pub fn cells_to_measure(rungs: &[Rung]) -> Vec<super::measure_grid::Cell> {
    let mut out: Vec<super::measure_grid::Cell> = Vec::new();
    for cell in rungs
        .iter()
        .filter(|r| !r.quality.is_enough_to_build_on())
        .filter_map(cell_of)
    {
        if !out.contains(&cell) {
            out.push(cell);
        }
    }
    out
}

/// These rungs with what the store already measured for them (T680, the owner's decision of
/// 2026-10-02): a rung that is not measured, and whose point (`cell_of`) is among `points`,
/// takes that point's score — measured on this material, or lent to it when `borrowed`.
/// **Only from a point that was really measured**, at exactly this bitrate and height: a rung
/// edited by hand is never marked measured otherwise. Everything else is left as it was.
pub fn with_measured(
    rungs: &[Rung],
    points: &[super::measured_ladder::Point],
    borrowed: bool,
) -> Vec<Rung> {
    rungs
        .iter()
        .map(|r| {
            let mut r = r.clone();
            if !r.quality.is_enough_to_build_on() {
                if let Some(cell) = cell_of(&r) {
                    if let Some(p) = points
                        .iter()
                        .find(|p| p.bitrate_mbps == cell.bitrate_mbps && p.height == cell.height)
                    {
                        r.quality = Quality::from_vmaf(p.vmaf, borrowed);
                    }
                }
            }
            r
        })
        .collect()
}

/// The ceiling and the buffer for a rung, in bits per second.
///
/// The same arithmetic as for preparing a single file, and deliberately the same function:
/// two copies of this rule would drift, and the drift would show up as viewers freezing on
/// one path and not the other.
fn peak_control(bitrate_bps: u64) -> (u64, u64) {
    let (maxrate_kbps, bufsize_kbps) =
        super::convert_plan::peak_control((bitrate_bps / 1000).max(1) as u32);
    (
        u64::from(maxrate_kbps) * 1000,
        u64::from(bufsize_kbps) * 1000,
    )
}

// ---------- checking a ladder a person has edited (T184) ----------

/// How far apart neighbouring rungs are allowed to be.
///
/// Closer than one and a half and they are duplicates a viewer cannot tell apart; further
/// than double and a connection that cannot hold the upper one drops all the way past the
/// lower.
const MIN_STEP: f64 = 1.5;
const MAX_STEP: f64 = 2.0;

/// How much larger than the ceiling the buffer may be before peaks get through.
const BUFSIZE_OVER_MAXRATE: f64 = 1.1;

/// What is wrong with a rung.
///
/// Every objection names the rung it is about: a person editing the third rung wants to be
/// told about the third rung, not about "the ladder".
// Not `Eq`: one of the objections carries how many times apart two rungs are, and that is
// a fraction. Rounding it to fit an equality nobody needs would throw away the very number
// the person is being shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Objection {
    /// Above the source there is no more detail to be had, only weight.
    RungAboveSource { index: usize, source_bps: u64 },
    /// The buffer is larger than the ceiling by enough to let peaks through.
    ///
    /// The recorded case: ceiling 45 with buffer 60 produced peaks of 54, and viewers
    /// froze on them.
    BufsizeTooLarge { index: usize, maxrate_bps: u64 },
    /// The variant does not fit the level written on it, and here is which limit it breaks.
    LevelExceeded {
        index: usize,
        level: String,
        limits: Vec<super::convert_plan::LevelLimit>,
    },
    /// The rungs are not in descending order.
    OutOfOrder { index: usize },
    /// Two rungs are too close together to tell apart, or too far apart to bridge.
    BadStep { index: usize, times: f64 },
}

impl Objection {
    /// The objection as a code and its numbers, for anything that has to report it.
    ///
    /// **The one place these turn into something showable.** They used to turn into words on
    /// the ladder screen and nowhere else, so a task that stopped on one had no way to say
    /// which — and writing it a second set of phrases would have been two descriptions of one
    /// rule, drifting apart from the day they were written (T444).
    ///
    /// The index is one-based here, as it is on screen: a person counting rungs starts at one.
    pub fn detail(&self) -> super::wording::Detail {
        use super::wording::{Detail, DetailCode};
        match self {
            Self::RungAboveSource { index, source_bps } => {
                Detail::new(DetailCode::ObjectionRungAboveSource)
                    .with("index", (*index as u64) + 1)
                    .with("source_bps", *source_bps)
            }
            Self::BufsizeTooLarge { index, maxrate_bps } => {
                Detail::new(DetailCode::ObjectionBufsizeTooLarge)
                    .with("index", (*index as u64) + 1)
                    .with("maxrate_bps", *maxrate_bps)
            }
            Self::LevelExceeded { index, level, .. } => {
                Detail::new(DetailCode::ObjectionLevelExceeded)
                    .with("index", (*index as u64) + 1)
                    .with("level", level.clone())
            }
            Self::OutOfOrder { index } => {
                Detail::new(DetailCode::ObjectionOutOfOrder).with("index", (*index as u64) + 1)
            }
            Self::BadStep { index, times } => Detail::new(DetailCode::ObjectionBadStep)
                .with("index", (*index as u64) + 1)
                .with("times", format!("{times:.1}")),
        }
    }
}

/// Whether a batch may send this ladder to a server without asking anybody (T439).
///
/// **The gate is on the chain and not on the button, and that narrows what the task asked
/// for.** The owner's decision was "automatic, stopping on an objection". An objection is a
/// trade rather than an impossibility: a step of 2.75× between two rungs hurts a viewer whose
/// connection falls in the gap, and somebody looking at that on screen may know their
/// audience and accept it. Barring the button would take away a decision they can see and
/// have made. What they cannot see is a ladder chosen while the window was shut — so this
/// stops the chain, and only the chain.
///
/// A pure function, and separate from the task that uses it, so that what stops a batch can
/// be checked without a film, an encoder or a server.
pub fn may_build_unasked(objections: &[Objection]) -> bool {
    objections.is_empty()
}

/// Whether two neighbouring rungs are acceptably far apart.
///
/// **The grid has to be allowed for, or this objects to ladders the project's own script
/// produces.** At an anchor of 15 the script gives 15, 8, 4, 3 — and 4 over 3 is 1.33,
/// outside the stated range of one and a half to two. That ladder is not wrong: 4 is simply
/// the nearest whole megabit to 4.5, and near the bottom of a ladder half a megabit is a
/// sixth of the value.
///
/// So the range is widened by exactly the rounding that produced it — half a megabit — and
/// **only for rungs that are on the grid.** A value off the grid was not produced by that
/// rounding and gets no allowance for it; that is what keeps a hand-edited 1.1 against 1.0
/// from passing as a step.
///
/// The earlier form of this check gave each rung its own half-megabit and then read the two
/// bounds from two contradictory worlds. It let a threefold hole through — 3 against 1,
/// which is the very failure the rule exists for — and could not fire at all below two and
/// a half megabits.
pub(crate) fn step_is_allowable(above_bps: u64, below_bps: u64) -> bool {
    let above = above_bps as f64;
    let below = below_bps as f64;

    if !above_bps.is_multiple_of(MBIT) || !below_bps.is_multiple_of(MBIT) {
        let times = above / below;
        return (MIN_STEP..=MAX_STEP).contains(&times);
    }

    let half = MBIT as f64 / 2.0;
    above >= MIN_STEP * below - half && above <= MAX_STEP * below + half
}

/// Check a ladder, whoever wrote it.
///
/// **Every** objection comes back, not the first: an edited ladder often has several, and a
/// person shown one at a time has to go round the loop once per objection.
pub fn validate(rungs: &[Rung], source: &SourceFacts, fps: u32) -> Vec<Objection> {
    let mut out = Vec::new();

    // Above the source, in the same terms the top was capped in — otherwise a perfectly
    // sound ladder over an HEVC source would be objected to on every rung.
    let cap = if source.heavier_codec {
        (source.bitrate_bps as f64 * HEVC_TO_H264) as u64
    } else {
        source.bitrate_bps
    };

    for (i, rung) in rungs.iter().enumerate() {
        if cap > 0 && rung.bitrate_bps > cap {
            out.push(Objection::RungAboveSource {
                index: i,
                source_bps: cap,
            });
        }
        if rung.bufsize_bps as f64 > rung.maxrate_bps as f64 * BUFSIZE_OVER_MAXRATE {
            out.push(Objection::BufsizeTooLarge {
                index: i,
                maxrate_bps: rung.maxrate_bps,
            });
        }
        let limits = super::convert_plan::level_exceeded(&rung.level, rung.width, rung.height, fps);
        if !limits.is_empty() {
            out.push(Objection::LevelExceeded {
                index: i,
                level: rung.level.clone(),
                limits,
            });
        }

        if let Some(above) = i.checked_sub(1).and_then(|j| rungs.get(j)) {
            if rung.bitrate_bps >= above.bitrate_bps {
                out.push(Objection::OutOfOrder { index: i });
            } else if rung.bitrate_bps > 0 {
                let times = above.bitrate_bps as f64 / rung.bitrate_bps as f64;
                if !step_is_allowable(above.bitrate_bps, rung.bitrate_bps) {
                    out.push(Objection::BadStep { index: i, times });
                }
            }
        }
    }
    out
}
