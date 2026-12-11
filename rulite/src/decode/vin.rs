//! Scalar VIN functions, ported 1:1 from `src/vpic/vin-functions.ts`
//! (themselves a port of the vPIC dump's fVinWMI, fVinDescriptor,
//! fVINCheckDigit, fVINCheckDigit2, fVinModelYear2).
//!
//! Timestamps in this module are epoch milliseconds (f64); the TS
//! port compares "YYYY-MM-DD HH:MM:SS.mmm" strings, whose order is
//! the same. `fmt_ts` renders ms back to that string form where a
//! string is observable (dedup keys).

/// vpic.fVinWMI: 3 characters, or 6 (1-3 + 12-14) when position 3 is '9'.
pub fn vin_wmi(vin: &str) -> String {
    let mut wmi: String = if vin.len() > 3 {
        vin.chars().take(3).collect()
    } else {
        vin.to_string()
    };
    if wmi.chars().nth(2) == Some('9') && vin.len() >= 14 {
        wmi.push_str(&vin.chars().skip(11).take(3).collect::<String>());
    }
    wmi
}

/// vpic.fVinDescriptor: VIN padded with '*', check digit masked,
/// first 11 (or 14) chars.
pub fn vin_descriptor(vin: &str) -> String {
    let mut padded = format!("{}*****************", vin.trim());
    padded = padded.chars().take(17).collect();
    let masked = format!(
        "{}*{}",
        padded.chars().take(8).collect::<String>(),
        padded.chars().skip(9).collect::<String>()
    );
    let descriptor: String = if masked.chars().nth(2) == Some('9') {
        masked.chars().take(14).collect()
    } else {
        masked.chars().take(11).collect()
    };
    descriptor.to_uppercase()
}

fn transliteration(ch: char) -> i64 {
    match ch {
        '0'..='9' => ch as i64 - '0' as i64,
        'A' => 1,
        'B' => 2,
        'C' => 3,
        'D' => 4,
        'E' => 5,
        'F' => 6,
        'G' => 7,
        'H' => 8,
        'J' => 1,
        'K' => 2,
        'L' => 3,
        'M' => 4,
        'N' => 5,
        'P' => 7,
        'R' => 9,
        'S' => 2,
        'T' => 3,
        'U' => 4,
        'V' => 5,
        'W' => 6,
        'X' => 7,
        'Y' => 8,
        'Z' => 9,
        _ => -1,
    }
}

const WEIGHTS: [i64; 17] = [8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];

/// The TS patterns are single-char classes tested case-insensitively;
/// the ',' inside the classes is a literal member, as in the source.
fn pattern_default(ch: char) -> bool {
    let l = ch.to_ascii_lowercase();
    matches!(l, 'a'..='h' | ',' | 'j'..='n' | 'p' | 'r'..='z' | '0'..='9')
}

fn pattern_my(ch: char) -> bool {
    let l = ch.to_ascii_lowercase();
    matches!(l, 'a'..='h' | ',' | 'j'..='n' | 'p' | 'r'..='t' | 'v'..='y' | '1'..='9')
}

fn pattern_numbers(ch: char) -> bool {
    ch.is_ascii_digit()
}

fn check_digit(vin: &str, pattern_for: impl Fn(usize, char) -> fn(char) -> bool) -> String {
    let chars: Vec<char> = vin.chars().collect();
    if chars.len() != 17 {
        return String::new();
    }
    let pos3 = chars[2];
    let mut sum: i64 = 0;
    for i in 1..=17usize {
        let ch = chars[i - 1];
        if !pattern_for(i, pos3)(ch) {
            return "?".to_string();
        }
        sum += transliteration(ch) * WEIGHTS[i - 1];
    }
    let remainder = sum.rem_euclid(11);
    if remainder == 10 {
        "X".to_string()
    } else {
        remainder.to_string()
    }
}

/// vpic.fVINCheckDigit (used by the error-correction step).
// The branch ladder mirrors the TS clauses 1:1 on purpose —
// several branches intentionally share a body.
#[allow(clippy::if_same_then_else)]
pub fn vin_check_digit(vin: &str) -> String {
    check_digit(vin, |i, pos3| {
        if i == 10 {
            pattern_my
        } else if (i == 13 || i == 14) && pos3 == '9' {
            pattern_default
        } else if (i == 13 || i == 14) && pos3 != '9' {
            pattern_numbers
        } else if i >= 15 {
            pattern_numbers
        } else {
            pattern_default
        }
    })
}

/// vpic.fVINCheckDigit2 (used for error code 1).
#[allow(clippy::if_same_then_else)]
pub fn vin_check_digit2(vin: &str, is_car_mpv_lt: bool) -> String {
    check_digit(vin, |i, pos3| {
        if i == 10 {
            pattern_my
        } else if i == 13 && pos3 != '9' && is_car_mpv_lt {
            pattern_numbers
        } else if i == 14 && pos3 != '9' {
            pattern_numbers
        } else if i >= 15 {
            pattern_numbers
        } else {
            pattern_default
        }
    })
}

/// Model-year cycle from position 10 (A=2010 ... Y=2030, 1=2031 ... 9=2039).
fn base_model_year(pos10: char) -> Option<i64> {
    match pos10 {
        'A'..='H' => Some(2010 + (pos10 as i64 - 'A' as i64)),
        'J'..='N' => Some(2010 + (pos10 as i64 - 'A' as i64) - 1),
        'P' => Some(2023),
        'R'..='T' => Some(2010 + (pos10 as i64 - 'A' as i64) - 3),
        'V'..='Y' => Some(2010 + (pos10 as i64 - 'A' as i64) - 4),
        '1'..='9' => Some(2031 + (pos10 as i64 - '1' as i64)),
        _ => None,
    }
}

/// Passenger car, MPV, or light truck (TruckTypeId 1): the 49 CFR
/// 565 model-year rule applies. Mirrors `isCarMpvLightTruck` over
/// the (vehicleTypeId, truckTypeId) pair of a WMI record.
pub fn is_car_mpv_light_truck(info: Option<(Option<i64>, Option<i64>)>) -> bool {
    let Some((vehicle_type_id, truck_type_id)) = info else {
        return false;
    };
    vehicle_type_id == Some(2)
        || vehicle_type_id == Some(7)
        || (vehicle_type_id == Some(3) && truck_type_id == Some(1))
}

/// vpic.fVinModelYear2: positive when conclusive, negated when
/// only a guess, null when position 10 is not a model-year code.
/// `now_year` is the UTC year of "now".
// The branch ladder mirrors the TS clauses 1:1 on purpose —
// several branches intentionally share a body.
#[allow(clippy::if_same_then_else)]
pub fn vin_model_year2(
    vin: &str,
    wmi_info: Option<(Option<i64>, Option<i64>)>,
    now_year: i64,
) -> Option<i64> {
    let upper = vin.to_uppercase();
    if upper.chars().count() < 10 {
        return None;
    }
    let mut model_year = base_model_year(upper.chars().nth(9)?)?;
    let mut conclusive = false;
    let car_lt = is_car_mpv_light_truck(wmi_info);
    let pos7 = upper.chars().nth(6)?;
    if car_lt && pos7.is_ascii_digit() {
        model_year -= 30;
        conclusive = true;
    }
    if car_lt && pos7.is_ascii_alphabetic() && pos7.is_ascii_uppercase() {
        conclusive = true;
    }
    if model_year > now_year + 2 {
        model_year -= 30;
        conclusive = true;
    }
    Some(if conclusive { model_year } else { -model_year })
}

/// Render epoch millis as "YYYY-MM-DD HH:MM:SS.mmm" (UTC) — the
/// string form the TS port compares and dedups on. Inverse of the
/// builder's parse (civil-from-days, Howard Hinnant).
pub fn fmt_ts(ms: f64) -> String {
    let ms = ms as i64;
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (hh, mm, ss, msec) = (
        rem / 3_600_000,
        (rem / 60_000) % 60,
        (rem / 1_000) % 60,
        rem % 1_000,
    );
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}.{msec:03}")
}

/// The dedup-key rendering of a nullable timestamp: the TS port
/// interpolates the raw value into a template string, where null
/// renders as "null".
pub fn ts_key(ms: Option<f64>) -> String {
    match ms {
        Some(v) => fmt_ts(v),
        None => "null".to_string(),
    }
}
