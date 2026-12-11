//! Port of `src/vpic/decode-core.ts` (vpic.spvindecode_core):
//! one decoding pass of a VIN for one candidate model year, plus
//! the conversion step of `src/vpic/conversions.ts`.
//!
//! Timestamps are epoch millis (f64) where the TS port carries
//! "YYYY-MM-DD HH:MM:SS.mmm" strings; their orderings agree, and
//! the only string form that leaks into output (the defaults
//! dedup key) is reproduced with `vin::ts_key`.

use super::decimal::evaluate_decimal_expression;
use super::errors::sp_vin_decode_error_code;
use super::items::{compare_rank, nulls_first_desc, pg_int, ItemList, NewItem};
use super::keys::{
    build_var_keys, formula_keys_match, formula_value, pattern_keys_match, to_formula_keys,
};
use super::spec::vehicle_spec_candidates;
use super::vin::{is_car_mpv_light_truck, vin_check_digit2, vin_descriptor, vin_wmi};
use super::{CoreData, SchemaRecord, WmiRecord};
use crate::Snapshot;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Elements the Pattern query skips (they come from the WMI or
/// the model year).
const WMI_LEVEL_ELEMENTS: &[i64] = &[26, 27, 29, 39];
/// Elements exempt from "one value per element" ranking.
const MULTI_VALUE_ELEMENTS: &[i64] = &[121, 129, 150, 154, 155, 114, 169, 186];
const OFF_ROAD_BODY_CLASSES: &[&str] = &[
    "69", "84", "86", "88", "97", "105", "113", "124", "126", "127",
];
const INCOMPLETE_BODY_CLASSES: &[&str] = &[
    "65", "107", "70", "74", "63", "72", "112", "62", "64", "76", "78", "71", "77", "67", "116",
    "75",
];

const OFF_ROAD_NOTE: &str =
    " NOTE: Disregard if this is an off-road vehicle PIN, as check digit calculation may not be accurate.";
const CHECK_DIGIT_EXCLUSION_NOTE: &str =
    " NOTE: Check Digit Exception - The check digit was given an exception based on data from the OEM indicating an error on production.";

pub struct CorePassInput {
    pub pass: i64,
    pub model_year: Option<i64>,
    pub vin: String,
    pub model_year_source: String,
    pub conclusive: bool,
    pub error12: bool,
}

pub struct CoreContext<'a> {
    pub snap: &'a Snapshot,
    pub core: &'a CoreData,
    pub wmi: Option<&'a WmiRecord>,
    pub schemas: &'a HashMap<i64, Arc<SchemaRecord>>,
    /// "YYYY-MM-DD HH:MM:SS.mmm" of NOW(), as epoch ms.
    pub now_ms: f64,
}

pub struct CorePassResult {
    pub items: Vec<super::items::DecodingItem>,
    pub return_code: String,
}

fn year_matches(model_year: Option<i64>, year_from: i64, year_to: Option<i64>) -> bool {
    match model_year {
        None => true,
        Some(y) => y >= year_from && y <= year_to.unwrap_or(2999),
    }
}

/// PostgreSQL text concatenation: any NULL operand makes the
/// result NULL.
fn concat_null(parts: &[Option<&str>]) -> Option<String> {
    if parts.iter().any(|p| p.is_none()) {
        return None;
    }
    Some(parts.iter().map(|p| p.unwrap()).collect())
}

fn append_info(info: Option<String>, text: Option<String>) -> Option<String> {
    // TS: concatNull(info ?? "", text) — info ?? "" is never null,
    // so the result is null only when text is null.
    let combined = format!("{}{}", info.unwrap_or_default(), text?);
    Some(combined.trim().chars().take(500).collect())
}

/// The conversion step of vpic.spvindecode_core (see
/// conversions.ts): derives missing units by evaluating
/// vpic.Conversion formulas with '#x#' replaced by the source
/// item's AttributeId.
fn apply_conversions(list: &mut ItemList, core: &CoreData) {
    // The cursor is evaluated once: items inserted by conversions
    // are not converted again.
    let mut cursor: Vec<(usize, i64)> = Vec::new(); // (item index, conversion id)
    for (idx, item) in list.items.iter().enumerate() {
        for c in core
            .conversions
            .iter()
            .filter(|c| c.from_element_id == item.element_id)
        {
            cursor.push((idx, c.id));
        }
    }
    let conv_by_id: HashMap<i64, &super::ConversionDef> =
        core.conversions.iter().map(|c| (c.id, c)).collect();
    cursor.sort_by(|(ia, ca), (ib, cb)| {
        let (a, b) = (&list.items[*ia], &list.items[*ib]);
        b.priority
            .cmp(&a.priority)
            .then_with(|| nulls_first_desc(a.created_on, b.created_on))
            .then_with(|| ca.cmp(cb))
    });
    // Snapshot the (item fields, conversion) pairs before mutating.
    let work: Vec<(super::items::DecodingItem, super::ConversionDef)> = cursor
        .into_iter()
        .map(|(idx, cid)| (list.items[idx].clone(), (*conv_by_id[&cid]).clone()))
        .collect();
    for (item, c) in work {
        if list.has_element(c.to_element_id) {
            continue;
        }
        let formula = c
            .formula
            .replace("#x#", item.attribute_id.as_deref().unwrap_or(""));
        let result = evaluate_decimal_expression(&formula).unwrap_or_else(|_| "0".to_string());
        let source_full = format!("Conversion {}: {}", c.id, formula);
        let source: String = source_full.chars().take(50).collect();
        list.add(NewItem {
            created_on: None,
            pattern_id: item.pattern_id,
            keys: item.keys.clone(),
            vin_schema_id: item.vin_schema_id,
            wmi_id: item.wmi_id,
            element_id: c.to_element_id,
            attribute_id: Some(result.clone()),
            value: Some(result),
            source,
            priority: 100,
            to_be_qced: None,
            resolved: None,
        });
    }
}

pub fn spvindecode_core(input: &CorePassInput, ctx: &CoreContext) -> CorePassResult {
    let CorePassInput {
        pass,
        model_year,
        vin,
        model_year_source,
        ..
    } = input;
    let core = ctx.core;
    let wmi = ctx.wmi;
    let var_wmi = vin_wmi(vin);
    let descriptor = vin_descriptor(vin);
    let mut list = ItemList::new(*pass);
    let elements = core.element_map();
    let var_keys = build_var_keys(vin);

    let mut return_code = String::new();
    // TS declares these uninitialized (undefined); the error-7
    // branch sets them to "", every other path leaves them
    // undefined — None here is exactly that.
    let mut corrected_vin: Option<String> = None;
    let mut error_bytes: Option<String> = None;
    let mut unused_positions: Option<String> = None;
    let mut additional_info: Option<String> = None;

    let is_public = |w: Option<&WmiRecord>| -> bool {
        match w {
            Some(w) => match w.public_availability_ms {
                Some(p) => p <= ctx.now_ms,
                None => false,
            },
            None => false,
        }
    };

    let wmi_id: Option<i64> = match wmi {
        Some(w) if w.wmi == var_wmi && is_public(Some(w)) => Some(w.id),
        _ => None,
    };

    if wmi_id.is_none() || wmi.is_none() {
        return_code += " 7 ";
        corrected_vin = Some(String::new());
        error_bytes = Some(String::new());
    } else if let Some(wmi) = wmi {
        // Pattern items (priority = Wmi_VinSchema.YearFrom), ORDER BY P.Id
        let mut collected: Vec<(&super::PatternRow, &SchemaRecord, i64)> = Vec::new();
        for (schema_id, year_from, year_to) in &wmi.schemas {
            if !year_matches(*model_year, *year_from, *year_to) {
                continue;
            }
            let Some(schema) = ctx.schemas.get(schema_id) else {
                continue;
            };
            if schema.to_be_qced {
                continue;
            }
            for row in &schema.patterns {
                if WMI_LEVEL_ELEMENTS.contains(&row.element_id) {
                    continue;
                }
                let Some(element) = elements.get(&row.element_id) else {
                    continue;
                };
                if element.decode.is_none() || element.is_private {
                    continue;
                }
                if !pattern_keys_match(&var_keys, &row.keys) {
                    continue;
                }
                collected.push((row, &**schema, *year_from));
            }
        }
        collected.sort_by_key(|a| a.0.id);
        for (row, schema, year_from) in collected {
            list.add(NewItem {
                created_on: row.changed_on,
                pattern_id: Some(row.id),
                keys: Some(row.keys.to_uppercase()),
                vin_schema_id: Some(schema.id),
                wmi_id: Some(wmi.id),
                element_id: row.element_id,
                attribute_id: Some(row.attribute_id.clone()),
                value: Some("XXX".to_string()),
                source: "Pattern".to_string(),
                priority: year_from,
                to_be_qced: Some(schema.to_be_qced),
                resolved: row.resolved.clone(),
            });
        }

        // Engine Model -> EngineModelPattern items
        let engine_item = {
            let mut cands = list.for_element(18);
            cands.sort_by(|a, b| {
                b.priority
                    .cmp(&a.priority)
                    .then_with(|| nulls_first_desc(a.created_on, b.created_on))
                    .then_with(|| b.seq.cmp(&a.seq))
            });
            cands.first().map(|d| (*d).clone())
        };
        if let Some(engine_item) = engine_item {
            if let Some(attr) = &engine_item.attribute_id {
                let key = attr.trim().to_lowercase();
                for p in ctx.snap.engine_patterns(&key) {
                    list.add(NewItem {
                        created_on: p.changed_on,
                        pattern_id: engine_item.pattern_id,
                        keys: engine_item.keys.clone(),
                        vin_schema_id: engine_item.vin_schema_id,
                        wmi_id: Some(wmi.id),
                        element_id: p.element_id,
                        attribute_id: Some(p.attribute_id.clone()),
                        value: Some("XXX".to_string()),
                        source: "EngineModelPattern".to_string(),
                        priority: 50,
                        to_be_qced: None,
                        resolved: p.resolved.clone(),
                    });
                }
            }
        }

        // Vehicle type (from the WMI)
        if let (Some(vt_id), Some(vt_name)) = (wmi.vehicle_type_id, &wmi.vehicle_type_name) {
            list.add(NewItem {
                created_on: wmi.changed_on,
                pattern_id: None,
                keys: Some(var_wmi.to_uppercase()),
                vin_schema_id: None,
                wmi_id: Some(wmi.id),
                element_id: 39,
                attribute_id: Some(vt_id.to_string()),
                value: Some(vt_name.to_uppercase()),
                source: "VehType".to_string(),
                priority: 100,
                to_be_qced: None,
                resolved: None,
            });
        }

        // Manufacturer name and id (inserted even when the
        // manufacturer is missing)
        let mfr_id = if wmi.manufacturer_name.is_some() {
            wmi.manufacturer_id
        } else {
            None
        };
        let mfr_name = wmi.manufacturer_name.as_ref().map(|n| n.to_uppercase());
        let mfr_id_text = mfr_id.map(|id| id.to_string());
        list.add(NewItem {
            created_on: None,
            pattern_id: None,
            keys: Some(var_wmi.to_uppercase()),
            vin_schema_id: None,
            wmi_id,
            element_id: 27,
            attribute_id: mfr_id_text.clone(),
            value: mfr_name.clone(),
            source: "Manu. Name".to_string(),
            priority: 100,
            to_be_qced: None,
            resolved: None,
        });
        list.add(NewItem {
            created_on: None,
            pattern_id: None,
            keys: Some(var_wmi.to_uppercase()),
            vin_schema_id: None,
            wmi_id,
            element_id: 157,
            attribute_id: mfr_id_text.clone(),
            value: mfr_id_text.clone(),
            source: "Manu. Id".to_string(),
            priority: 100,
            to_be_qced: None,
            resolved: None,
        });

        // Model year
        if let Some(my) = model_year {
            list.add(NewItem {
                created_on: None,
                pattern_id: None,
                keys: Some(model_year_source.clone()),
                vin_schema_id: None,
                wmi_id: None,
                element_id: 29,
                attribute_id: Some(my.to_string()),
                value: Some(my.to_string()),
                source: "ModelYear".to_string(),
                priority: 100,
                to_be_qced: None,
                resolved: None,
            });
        }

        // Formula patterns (digits of var_keys as '#'); no
        // element/visibility filters in the source
        let formula_keys = to_formula_keys(&var_keys);
        let schema_ids: HashSet<i64> = wmi
            .schemas
            .iter()
            .filter(|(_, from, to)| year_matches(*model_year, *from, *to))
            .map(|(id, _, _)| *id)
            .collect();
        let mut formulas: Vec<(&super::PatternRow, i64)> = Vec::new();
        for schema_id in &schema_ids {
            if let Some(schema) = ctx.schemas.get(schema_id) {
                for row in &schema.patterns {
                    if !row.keys.contains('#') || WMI_LEVEL_ELEMENTS.contains(&row.element_id) {
                        continue;
                    }
                    if formula_keys_match(&formula_keys, &row.keys) {
                        formulas.push((row, *schema_id));
                    }
                }
            }
        }
        formulas.sort_by_key(|a| a.0.id);
        for (row, schema_id) in formulas {
            list.add(NewItem {
                created_on: row.changed_on,
                pattern_id: Some(row.id),
                keys: Some(row.keys.clone()),
                vin_schema_id: Some(schema_id),
                wmi_id: None,
                element_id: row.element_id,
                attribute_id: Some(row.attribute_id.clone()),
                value: Some(formula_value(&var_keys, &row.keys)),
                source: "Formula Pattern".to_string(),
                priority: 100,
                to_be_qced: None,
                resolved: None,
            });
        }

        // RANK() per element; keep rank 1 (multi-value elements excepted)
        let mut by_element: HashMap<i64, Vec<usize>> = HashMap::new();
        for (idx, item) in list.items.iter().enumerate() {
            if MULTI_VALUE_ELEMENTS.contains(&item.element_id) {
                continue;
            }
            by_element.entry(item.element_id).or_default().push(idx);
        }
        let mut losers: HashSet<i64> = HashSet::new();
        for group in by_element.values() {
            let mut sorted: Vec<&super::items::DecodingItem> =
                group.iter().map(|&i| &list.items[i]).collect();
            sorted.sort_by(|a, b| compare_rank(a, b));
            for item in sorted.iter().skip(1) {
                losers.insert(item.seq);
            }
        }
        list.remove_where(|item| losers.contains(&item.seq));

        // Make: from the model (Make_Model), else the WMI's only make
        let model_item = list.for_element(28).first().map(|d| (*d).clone());
        let model_id = pg_int(model_item.as_ref().and_then(|m| m.attribute_id.as_deref()));
        if let (Some(model_item), Some(mid)) = (&model_item, model_id) {
            let makes = match model_item.vin_schema_id {
                Some(sid) => ctx.snap.model_makes(sid, mid, core.buckets_schema),
                None => Vec::new(),
            };
            for (make_id, make_name) in makes {
                list.add(NewItem {
                    created_on: None,
                    pattern_id: model_item.pattern_id,
                    keys: model_item.keys.clone(),
                    vin_schema_id: model_item.vin_schema_id,
                    wmi_id: None,
                    element_id: 26,
                    attribute_id: Some(make_id.to_string()),
                    value: Some(make_name.to_uppercase()),
                    source: "pattern - model".to_string(),
                    priority: 1000,
                    to_be_qced: None,
                    resolved: None,
                });
            }
        } else if wmi.makes.len() == 1 {
            let (make_id, make_name) = &wmi.makes[0];
            list.add(NewItem {
                created_on: wmi.changed_on,
                pattern_id: None,
                keys: Some(var_wmi.clone()),
                vin_schema_id: None,
                wmi_id: Some(wmi.id),
                element_id: 26,
                attribute_id: Some(make_id.to_string()),
                value: Some(make_name.to_uppercase()),
                source: "Make".to_string(),
                priority: -100,
                to_be_qced: None,
                resolved: None,
            });
        }

        // Unit conversions (vpic.Conversion)
        apply_conversions(&mut list, core);

        // Vehicle specs
        let veh_type_item = list.for_element(39).first().map(|d| (*d).clone());
        let vehicle_type_id = pg_int(
            veh_type_item
                .as_ref()
                .and_then(|m| m.attribute_id.as_deref()),
        );
        let spec_schemas = if model_id.is_some() {
            let make_ids: Vec<i64> = wmi.makes.iter().map(|(id, _)| *id).collect();
            ctx.snap.spec_schemas(&make_ids)
        } else {
            std::sync::Arc::new(Vec::new())
        };
        let specs = vehicle_spec_candidates(
            &spec_schemas[..],
            wmi,
            vehicle_type_id,
            model_id,
            *model_year,
            &list.items,
        );
        for s in specs {
            list.add(NewItem {
                created_on: s.changed_on,
                pattern_id: Some(s.group_id),
                keys: Some(String::new()),
                vin_schema_id: Some(s.schema_id),
                wmi_id: None,
                element_id: s.element_id,
                attribute_id: Some(s.attribute_id.clone()),
                value: Some("XXX".to_string()),
                source: "Vehicle Specs".to_string(),
                priority: -100,
                to_be_qced: Some(s.to_be_qced),
                resolved: s.resolved.clone(),
            });
        }

        if !list.items.iter().any(|d| d.pattern_id.is_some()) {
            return_code += " 8 ";
            corrected_vin = Some(String::new());
            error_bytes = Some(String::new());
        } else {
            let err = sp_vin_decode_error_code(ctx.snap, vin, *model_year, Some(wmi), &list.items);
            return_code = err.return_code;
            corrected_vin = Some(err.corrected_vin);
            error_bytes = Some(err.error_bytes);
            unused_positions = err.unused_positions;
        }
    }

    // Glider / off-road warnings from the body class
    let body_class: Vec<Option<String>> = list
        .for_element(5)
        .iter()
        .map(|d| d.attribute_id.clone())
        .collect();
    if body_class.iter().any(|a| a.as_deref() == Some("64")) {
        return_code += " 9 ";
    }
    let mut is_off_road = false;
    if body_class.iter().any(|a| {
        a.as_ref()
            .map(|s| OFF_ROAD_BODY_CLASSES.contains(&s.as_str()))
            .unwrap_or(false)
    }) {
        return_code += " 10 ";
        is_off_road = true;
    }

    if model_year.is_none() {
        return_code += " 11 ";
    }

    let vehicle_type = list
        .for_element(39)
        .first()
        .and_then(|d| d.attribute_id.clone());
    let is_vin_exception_check_digit = match wmi {
        Some(w) => w.wmi == var_wmi && w.check_digit_exceptions.iter().any(|v| v == vin),
        None => false,
    };

    // Valid characters per position
    let vin_chars: Vec<char> = vin.chars().collect();
    let char_at = |j: usize| -> Option<char> {
        if j == 0 {
            None
        } else {
            vin_chars.get(j - 1).copied()
        }
    };
    let mut is_car_mpv_lt = false;
    let start_pos = if vin_chars.get(2) == Some(&'9') {
        15
    } else if is_car_mpv_light_truck(
        wmi.filter(|w| w.wmi == var_wmi)
            .map(|w| (w.vehicle_type_id, w.truck_type_id)),
    ) {
        is_car_mpv_lt = true;
        13
    } else {
        14
    };

    let mut invalid_chars = String::new();
    for j in 1..=(vin_chars.len() as i64) {
        if j == 9 && (is_off_road || is_vin_exception_check_digit) {
            continue;
        }
        let chr = vin_chars[(j - 1) as usize];
        // The TS check is a 4-way OR of independent clauses; for
        // j == 10 both the range clause and the position-10 clause
        // apply.
        let class1 = matches!(chr, '0'..='9' | 'A'..='H' | 'J'..='N' | 'P' | 'R'..='Z' | '*');
        let class2 = matches!(chr, '0'..='9' | '*');
        let class3 = matches!(chr, '0'..='9' | 'X' | '*');
        let class4 = matches!(chr, '1'..='9' | 'A'..='H' | 'J'..='N' | 'P' | 'R'..='T' | 'V'..='Y');
        let bad = (j != 9 && j < start_pos && !class1)
            || (j != 9 && j >= start_pos && !class2)
            || (j == 9 && !class3)
            || (j == 10 && !class4);
        if bad {
            let chr_s = chr.to_string();
            if corrected_vin.as_deref() == Some("") {
                corrected_vin = Some(vin.clone());
            }
            invalid_chars += &format!(", {j}:{chr_s}");
            if let Some(cv) = &corrected_vin {
                let cv_chars: Vec<char> = cv.chars().collect();
                let mut next: String = cv_chars.iter().take((j - 1) as usize).collect();
                next.push('!');
                next.push_str(
                    &cv_chars
                        .iter()
                        .skip(j as usize)
                        .take(100)
                        .collect::<String>(),
                );
                corrected_vin = Some(next);
            }
        }
    }
    if !invalid_chars.is_empty() {
        return_code += " 400 ";
    }
    if input.error12 {
        return_code += " 12 ";
    }

    // Default values for the vehicle type
    let vehicle_type_id = pg_int(vehicle_type.as_deref());
    if let Some(vt_id) = vehicle_type_id {
        let present: HashSet<i64> = list.items.iter().map(|d| d.element_id).collect();
        let mut seen: HashSet<String> = HashSet::new();
        for dv in &core.defaults {
            if dv.vehicle_type_id != vt_id || present.contains(&dv.element_id) {
                continue;
            }
            let Some(element) = elements.get(&dv.element_id) else {
                continue;
            };
            let value = if element.data_type.as_deref() == Some("lookup") && dv.default_value == "0"
            {
                "Not Applicable".to_string()
            } else {
                "XXX".to_string()
            };
            let key = format!(
                "{}|{}|{}|{}",
                super::vin::ts_key(dv.changed_on),
                dv.element_id,
                dv.default_value,
                value
            );
            if !seen.insert(key) {
                continue;
            }
            list.add(NewItem {
                created_on: dv.changed_on,
                pattern_id: None,
                keys: None,
                vin_schema_id: None,
                wmi_id: None,
                element_id: dv.element_id,
                attribute_id: Some(dv.default_value.clone()),
                value: Some(value),
                source: "Default".to_string(),
                priority: 10,
                to_be_qced: None,
                resolved: dv.resolved.clone(),
            });
        }
    }

    // Length / check digit
    if vin_chars.len() < 17 {
        return_code += " 6 ";
    } else if char_at(9).map(|c| c.to_string()).unwrap_or_default()
        != vin_check_digit2(vin, is_car_mpv_lt)
        && !is_vin_exception_check_digit
    {
        return_code += " 1 ";
    }

    let errors = return_code
        .replace(" 9 ", "")
        .replace(" 10 ", "")
        .replace(" 12 ", "")
        .trim()
        .to_string();
    if errors.is_empty() || errors == "14" {
        return_code = format!(" 0 {return_code}");
    }

    if return_code.contains(" 0 ") && list.for_element(28).is_empty() {
        return_code += " 14 ";
    }

    // TS: errorCodeText returns "" when the code or its text is
    // missing (?? ""), and additionalInfo is then that string.
    let error_code_text = |id: i64| -> String {
        core.error_codes
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.additional_error_text.clone())
            .unwrap_or_default()
    };
    if return_code.contains(" 4 ") {
        additional_info = Some(error_code_text(4));
    }
    if return_code.contains(" 5 ") {
        additional_info = Some(error_code_text(5));
    }
    if return_code.contains(" 14 ") {
        additional_info = append_info(
            additional_info,
            concat_null(&[
                Some(" Unused position(s): "),
                unused_positions.as_deref(),
                Some(". "),
            ]),
        );
    }
    if return_code.contains(" 400 ") {
        additional_info = append_info(
            additional_info,
            Some(format!(" Invalid character(s): {}. ", &invalid_chars[2..])),
        );
    }
    let body_class_now: Vec<Option<String>> = list
        .for_element(5)
        .iter()
        .map(|d| d.attribute_id.clone())
        .collect();
    if vehicle_type.as_deref() == Some("10")
        || body_class_now.iter().any(|a| {
            a.as_ref()
                .map(|s| INCOMPLETE_BODY_CLASSES.contains(&s.as_str()))
                .unwrap_or(false)
        })
    {
        additional_info = append_info(
            additional_info,
            Some(" Incomplete Vehicle Warning - Please be advised that the vehicle may have been altered and may not be an accurate representation of the vehicle in its current condition. ".to_string()),
        );
    }
    if !input.conclusive {
        additional_info = append_info(
            additional_info,
            Some(" The Model Year decoded for this VIN may be incorrect. If you know the Model year, please enter it and decode again to get more accurate information. ".to_string()),
        );
    }

    let mut codes: Vec<&super::ErrorCodeDef> = core
        .error_codes
        .iter()
        .filter(|e| return_code.contains(&format!(" {} ", e.id)))
        .collect();
    codes.sort_by_key(|e| e.id);
    let error_messages: Option<String> = if codes.is_empty() {
        None
    } else {
        let joined = codes
            .iter()
            .map(|e| {
                let note = if is_off_road && e.id == 1 {
                    OFF_ROAD_NOTE
                } else if is_vin_exception_check_digit && e.id == 0 {
                    CHECK_DIGIT_EXCLUSION_NOTE
                } else {
                    ""
                };
                format!("{}{}", e.name, note).trim().to_string()
            })
            .collect::<Vec<_>>()
            .join("; ");
        Some(joined.chars().take(500).collect())
    };
    let error_codes_str: Option<String> = if codes.is_empty() {
        None
    } else {
        Some(
            codes
                .iter()
                .map(|e| e.id.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )
    };

    // 'Corrections' rows
    let corrections: [(i64, Option<String>); 6] = [
        (142, corrected_vin),
        (143, error_codes_str),
        (191, error_messages),
        (144, error_bytes),
        (156, additional_info),
        (196, Some(descriptor)),
    ];
    for (element_id, value) in corrections {
        list.add(NewItem {
            created_on: None,
            pattern_id: None,
            keys: Some(String::new()),
            vin_schema_id: None,
            wmi_id: None,
            element_id,
            attribute_id: value.clone(),
            value,
            source: "Corrections".to_string(),
            priority: 999,
            to_be_qced: None,
            resolved: None,
        });
    }

    CorePassResult {
        items: list.items,
        return_code,
    }
}
