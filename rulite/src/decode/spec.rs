//! Vehicle Spec step of vpic.spvindecode_core, ported 1:1 from
//! `src/vpic/vehicle-spec.ts`: adds spec values (mostly safety
//! equipment) for the decoded make, model, vehicle type and model
//! year when all key patterns of a spec group match.

use super::items::DecodingItem;
use super::{SpecSchema, WmiRecord};
use std::collections::{HashMap, HashSet};

/// Elements that may hold several values; spec values may be
/// added even when present.
const MULTI_VALUE_ELEMENTS: &[i64] = &[1, 114, 121, 129, 150, 154, 155, 169, 186];

#[derive(Debug, Clone)]
pub struct SpecCandidate {
    pub element_id: i64,
    pub attribute_id: String,
    pub resolved: Option<String>,
    pub changed_on: Option<f64>,
    pub group_id: i64,
    pub schema_id: i64,
    pub to_be_qced: bool,
}

/// PostgreSQL `ORDER BY changedon DESC` puts NULLs first.
fn changed_on_desc(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    super::items::nulls_first_desc(a, b)
}

pub fn vehicle_spec_candidates(
    spec_schemas: &[SpecSchema],
    wmi: &WmiRecord,
    vehicle_type_id: Option<i64>,
    model_id: Option<i64>,
    model_year: Option<i64>,
    pass_items: &[DecodingItem],
) -> Vec<SpecCandidate> {
    let (Some(vehicle_type_id), Some(model_id)) = (vehicle_type_id, model_id) else {
        return Vec::new();
    };
    let wmi_makes: HashSet<i64> = wmi.makes.iter().map(|(id, _)| *id).collect();

    // tbl_tmpPatterns: spec groups of matching schemas
    let mut groups: Vec<(&SpecSchema, &super::SpecPatternGroup)> = Vec::new();
    for schema in spec_schemas {
        if !wmi_makes.contains(&schema.make_id) {
            continue;
        }
        if schema.vehicle_type_id != Some(vehicle_type_id) {
            continue;
        }
        if !schema.model_ids.contains(&model_id) {
            continue;
        }
        if !schema.years.is_empty()
            && (model_year.is_none() || !schema.years.contains(&model_year.unwrap()))
        {
            continue;
        }
        if schema.to_be_qced {
            continue;
        }
        for group in &schema.groups {
            groups.push((schema, group));
        }
    }

    // tbl_tmpPatternsEx: drop groups where any key pattern has no
    // matching decoding item. (The TS port lowercases both sides
    // per comparison; precomputing the item side once is the same
    // semantics without the allocation storm.)
    let item_attrs: Vec<(i64, String, i64)> = pass_items
        .iter()
        .map(|d| {
            (
                d.element_id,
                d.attribute_id.as_deref().unwrap_or("").to_lowercase(),
                d.seq,
            )
        })
        .collect();
    let matching: Vec<(&SpecSchema, &super::SpecPatternGroup)> = groups
        .into_iter()
        .filter(|(_, group)| {
            let mut total = 0usize;
            let mut matched_items: HashSet<i64> = HashSet::new();
            for (element_id, attribute_id) in &group.keys {
                let want = attribute_id.to_lowercase();
                let mut hits = 0usize;
                for (el, attr, seq) in &item_attrs {
                    if el == element_id && *attr == want {
                        hits += 1;
                        matched_items.insert(*seq);
                    }
                }
                total += hits.max(1);
            }
            total == matched_items.len()
        })
        .collect();

    // tbl_tbl1: non-key values whose element is not already decoded
    let present: HashSet<i64> = pass_items
        .iter()
        .filter(|d| !MULTI_VALUE_ELEMENTS.contains(&d.element_id))
        .map(|d| d.element_id)
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut candidates: Vec<SpecCandidate> = Vec::new();
    for (schema, group) in &matching {
        for (element_id, attribute_id, resolved, changed_on) in &group.values {
            if present.contains(element_id) {
                continue;
            }
            // SELECT DISTINCT over (iskey, schema, group, element,
            // attribute, changedon, tobeqced). The TS key renders
            // changedOn via template interpolation (null -> "null",
            // else the timestamp string).
            let key = format!(
                "{}|{}|{}|{}|{}|{}",
                schema.id,
                group.id,
                element_id,
                attribute_id,
                super::vin::ts_key(*changed_on),
                schema.to_be_qced
            );
            if !seen.insert(key) {
                continue;
            }
            candidates.push(SpecCandidate {
                element_id: *element_id,
                attribute_id: attribute_id.clone(),
                resolved: resolved.clone(),
                changed_on: *changed_on,
                group_id: group.id,
                schema_id: schema.id,
                to_be_qced: schema.to_be_qced,
            });
        }
    }

    // Keep one row per element: ROW_NUMBER() OVER (PARTITION BY
    // elementid ORDER BY ChangedOn DESC). The TS sort is stable,
    // so ties keep candidate order — Rust sort_by is stable too.
    let mut ordered = candidates;
    ordered.sort_by(|a, b| changed_on_desc(a.changed_on, b.changed_on));
    let mut by_element: HashMap<i64, SpecCandidate> = HashMap::new();
    let mut order: Vec<i64> = Vec::new();
    for c in ordered {
        by_element.entry(c.element_id).or_insert_with(|| {
            order.push(c.element_id);
            c
        });
    }
    // TS returns [...byElement.values()] — JS Map preserves
    // insertion order (first-win order above).
    order
        .into_iter()
        .map(|id| by_element.remove(&id).unwrap())
        .collect()
}
