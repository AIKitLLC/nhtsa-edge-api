//! Offline VIN decoder: a 1:1 Rust port of the TypeScript
//! decoder in `src/vpic/` (decode.ts + decode-core.ts and their
//! helpers), reading every lookup from the rulite snapshot
//! through the build-time `ranges` index.
//!
//! WHY: the TS decoder is the Worker's request path over ~143 MB
//! of JSON buckets behind a 4 MB LRU cache. This port runs the
//! same algorithm natively over the 32.8 MB compressed snapshot,
//! fully offline, so a VIN decode is a local function call (CLI,
//! batch jobs, agents) with no network and no asset juggling.
//!
//! WHAT: modules mirror the TS files one-to-one (vin, keys,
//! items, decimal, errors, spec, core) so a reviewer can diff
//! behavior file by file. Data shapes mirror src/vpic/types.ts.
//!
//! HOW: [`decode_vin`] is the entry point (CLI: `nhtsa-rulite
//! decode <VIN>`). Parity with the TS decoder is gated by
//! `rulite/tests/decode_parity.rs` over the repo's 300-VIN golden
//! fixture. Timestamps travel as epoch millis (f64); the TS
//! port's "YYYY-MM-DD HH:MM:SS.mmm" strings order identically,
//! and the one place a string is observable (a dedup key) is
//! reproduced exactly (see vin::ts_key).
//!
//! Honest limits: this is the *native offline* path. In-Worker
//! use still waits on rul-sqlite #111 (Store::open loads all
//! columns into RAM; measured ~275 MB RSS for this snapshot).

pub mod core;
pub mod decimal;
pub mod errors;
pub mod items;
pub mod keys;
pub mod spec;
pub mod vin;

use crate::{f64_col, text_col, Snapshot};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Materialized decode records cached on the Snapshot across
/// decodes (see Snapshot::decode_cache).
#[derive(Default)]
pub struct DecodeCache {
    pub core: Option<Arc<CoreData>>,
    pub wmi: HashMap<String, Arc<WmiRecord>>,
    pub schemas: HashMap<i64, Arc<SchemaRecord>>,
    pub specs: HashMap<Vec<i64>, Arc<Vec<SpecSchema>>>,
}

use crate::decode::items::{nulls_first_desc_number, pg_int, DecodingItem};
use crate::decode::vin::{fmt_ts, vin_descriptor, vin_model_year2, vin_wmi};

// ---------------------------------------------------------------------
// Data shapes (mirror of src/vpic/types.ts)
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ElementDef {
    pub id: i64,
    pub name: String,
    pub code: Option<String>,
    pub group_name: Option<String>,
    pub data_type: Option<String>,
    pub decode: Option<String>,
    pub is_private: bool,
    pub weight: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ErrorCodeDef {
    pub id: i64,
    pub name: String,
    pub additional_error_text: Option<String>,
    pub weight: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ConversionDef {
    pub id: i64,
    pub from_element_id: i64,
    pub to_element_id: i64,
    pub formula: String,
}

#[derive(Debug, Clone)]
pub struct DefaultValueDef {
    pub element_id: i64,
    pub vehicle_type_id: i64,
    pub default_value: String,
    pub resolved: Option<String>,
    pub changed_on: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct EngineModelPatternDef {
    pub element_id: i64,
    pub attribute_id: String,
    pub resolved: Option<String>,
    pub changed_on: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct WmiRecord {
    pub id: i64,
    pub wmi: String,
    pub manufacturer_id: Option<i64>,
    pub manufacturer_name: Option<String>,
    pub vehicle_type_id: Option<i64>,
    pub vehicle_type_name: Option<String>,
    pub truck_type_id: Option<i64>,
    pub public_availability_ms: Option<f64>,
    pub changed_on: Option<f64>,
    pub makes: Vec<(i64, String)>,
    /// (schema_id, year_from, year_to)
    pub schemas: Vec<(i64, i64, Option<i64>)>,
    pub check_digit_exceptions: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PatternRow {
    pub id: i64,
    pub keys: String,
    pub element_id: i64,
    pub attribute_id: String,
    pub resolved: Option<String>,
    pub changed_on: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct SchemaRecord {
    pub id: i64,
    pub to_be_qced: bool,
    pub patterns: Vec<PatternRow>,
}

#[derive(Debug, Clone)]
pub struct SpecPatternGroup {
    pub id: i64,
    pub keys: Vec<(i64, String)>,
    /// (element_id, attribute_id, resolved, changed_on)
    pub values: Vec<(i64, String, Option<String>, Option<f64>)>,
}

#[derive(Debug, Clone)]
pub struct SpecSchema {
    pub id: i64,
    pub make_id: i64,
    pub vehicle_type_id: Option<i64>,
    pub to_be_qced: bool,
    pub model_ids: Vec<i64>,
    pub years: Vec<i64>,
    pub groups: Vec<SpecPatternGroup>,
}

/// The core.json payload, loaded once per decode (small tables).
pub struct CoreData {
    pub dump_version: String,
    pub buckets_schema: i64,
    pub elements: Vec<ElementDef>,
    pub error_codes: Vec<ErrorCodeDef>,
    pub conversions: Vec<ConversionDef>,
    pub defaults: Vec<DefaultValueDef>,
}

impl CoreData {
    pub fn element_map(&self) -> HashMap<i64, &ElementDef> {
        self.elements.iter().map(|e| (e.id, e)).collect()
    }
}

// ---------------------------------------------------------------------
// Snapshot accessors used by the decode modules
// ---------------------------------------------------------------------

fn opt_i(v: f64) -> Option<i64> {
    if v == -1.0 {
        None
    } else {
        Some(v as i64)
    }
}

fn opt_ms(v: f64) -> Option<f64> {
    if v == -1.0 {
        None
    } else {
        Some(v)
    }
}

fn opt_text(t: &rulite_store::TableData, ci: usize, flag_ci: usize, row: usize) -> Option<String> {
    if f64_col(t, flag_ci)[row] != 0.0 {
        None
    } else {
        Some(text_col(t, ci).value_at(row).to_string())
    }
}

/// Rows of `t` whose text column `ci` equals `value` (dictionary
/// code scan — for the small unindexed tables).
fn rows_where_text_eq(t: &rulite_store::TableData, ci: usize, value: &str) -> Vec<usize> {
    let col = text_col(t, ci);
    match col.code_of(value) {
        Some(code) => {
            let code = code as f64;
            (0..col.len())
                .filter(|&row| col.codes[row] == code)
                .collect()
        }
        None => Vec::new(),
    }
}

impl Snapshot {
    /// Load the core tables (elements, error codes, conversions,
    /// defaults, meta) from the snapshot. Cached across decodes.
    pub fn core_data(&self) -> Result<Arc<CoreData>, String> {
        if let Some(core) = self.decode_cache.read().unwrap().core.clone() {
            return Ok(core);
        }
        let core = Arc::new(self.load_core_data()?);
        self.decode_cache.write().unwrap().core = Some(core.clone());
        Ok(core)
    }

    fn load_core_data(&self) -> Result<CoreData, String> {
        let missing =
            |t: &str| format!("snapshot has no {t} table (built before the decoder landed?)");
        let el = self.table(14).ok_or_else(|| missing("elements"))?;
        let mut elements = Vec::new();
        for row in 0..f64_col(&el, 0).len() {
            elements.push(ElementDef {
                id: f64_col(&el, 0)[row] as i64,
                name: text_col(&el, 1).value_at(row).to_string(),
                code: Some(text_col(&el, 2).value_at(row).to_string()),
                group_name: opt_text(&el, 3, 10, row),
                data_type: Some(text_col(&el, 4).value_at(row).to_string()),
                decode: opt_text(&el, 5, 6, row),
                is_private: f64_col(&el, 7)[row] != 0.0,
                weight: if f64_col(&el, 9)[row] != 0.0 {
                    None
                } else {
                    Some(f64_col(&el, 8)[row])
                },
            });
        }
        let ec = self.table(18).ok_or_else(|| missing("error_codes"))?;
        let mut error_codes = Vec::new();
        for row in 0..f64_col(&ec, 0).len() {
            error_codes.push(ErrorCodeDef {
                id: f64_col(&ec, 0)[row] as i64,
                name: text_col(&ec, 1).value_at(row).to_string(),
                additional_error_text: opt_text(&ec, 2, 3, row),
                weight: if f64_col(&ec, 5)[row] != 0.0 {
                    None
                } else {
                    Some(f64_col(&ec, 4)[row])
                },
            });
        }
        let cv = self.table(19).ok_or_else(|| missing("conversions"))?;
        let mut conversions = Vec::new();
        for row in 0..f64_col(&cv, 0).len() {
            conversions.push(ConversionDef {
                id: f64_col(&cv, 0)[row] as i64,
                from_element_id: f64_col(&cv, 1)[row] as i64,
                to_element_id: f64_col(&cv, 2)[row] as i64,
                formula: text_col(&cv, 3).value_at(row).to_string(),
            });
        }
        let df = self.table(15).ok_or_else(|| missing("defaults"))?;
        let mut defaults = Vec::new();
        for row in 0..f64_col(&df, 0).len() {
            defaults.push(DefaultValueDef {
                element_id: f64_col(&df, 0)[row] as i64,
                vehicle_type_id: f64_col(&df, 1)[row] as i64,
                default_value: text_col(&df, 2).value_at(row).to_string(),
                resolved: opt_text(&df, 3, 5, row),
                changed_on: opt_ms(f64_col(&df, 4)[row]),
            });
        }
        let meta = self.table(22).ok_or_else(|| missing("core_meta"))?;
        let mut dump_version = String::new();
        let mut buckets_schema = 4096i64;
        for row in 0..f64_col(&meta, 0).len() {
            match text_col(&meta, 0).value_at(row) {
                "dump_version" => {
                    dump_version = text_col(&meta, 1).value_at(row).to_string();
                }
                "buckets_schema" => {
                    buckets_schema = text_col(&meta, 1).value_at(row).parse().unwrap_or(4096);
                }
                _ => {}
            }
        }
        Ok(CoreData {
            dump_version,
            buckets_schema,
            elements,
            error_codes,
            conversions,
            defaults,
        })
    }

    /// The full WMI record for `var_wmi` (3 or 6 chars), or None.
    /// Cached across decodes.
    pub fn wmi_record(&self, var_wmi: &str) -> Option<Arc<WmiRecord>> {
        if let Some(rec) = self.decode_cache.read().unwrap().wmi.get(var_wmi) {
            return Some(rec.clone());
        }
        let rec = Arc::new(self.load_wmi_record(var_wmi)?);
        self.decode_cache
            .write()
            .unwrap()
            .wmi
            .insert(var_wmi.to_string(), rec.clone());
        Some(rec)
    }

    fn load_wmi_record(&self, var_wmi: &str) -> Option<WmiRecord> {
        let t = self.table(3)?;
        let code = text_col(&t, 0).code_of(var_wmi)?;
        let (start, _) = self.range(3, code as f64, -1.0)?;
        let row = start;
        let makes_t = self.table(4)?;
        let makes = match text_col(&makes_t, 0)
            .code_of(var_wmi)
            .and_then(|c| self.range(4, c as f64, -1.0))
        {
            Some((s, n)) => (s..s + n)
                .map(|r| {
                    (
                        f64_col(&makes_t, 1)[r] as i64,
                        text_col(&makes_t, 2).value_at(r).to_string(),
                    )
                })
                .collect(),
            None => Vec::new(),
        };
        let schemas_t = self.table(5)?;
        let schemas = match text_col(&schemas_t, 0)
            .code_of(var_wmi)
            .and_then(|c| self.range(5, c as f64, -1.0))
        {
            Some((s, n)) => (s..s + n)
                .map(|r| {
                    (
                        f64_col(&schemas_t, 1)[r] as i64,
                        f64_col(&schemas_t, 2)[r] as i64,
                        opt_i(f64_col(&schemas_t, 3)[r]),
                    )
                })
                .collect(),
            None => Vec::new(),
        };
        let check_digit_exceptions = match self.table(13) {
            Some(t13) => rows_where_text_eq(&t13, 0, var_wmi)
                .into_iter()
                .map(|r| text_col(&t13, 1).value_at(r).to_string())
                .collect(),
            None => Vec::new(),
        };
        Some(WmiRecord {
            id: f64_col(&t, 1)[row] as i64,
            wmi: var_wmi.to_string(),
            manufacturer_id: opt_i(f64_col(&t, 2)[row]),
            manufacturer_name: opt_text(&t, 3, 9, row),
            vehicle_type_id: opt_i(f64_col(&t, 4)[row]),
            vehicle_type_name: opt_text(&t, 5, 10, row),
            truck_type_id: opt_i(f64_col(&t, 7)[row]),
            public_availability_ms: opt_ms(f64_col(&t, 8)[row]),
            changed_on: opt_ms(f64_col(&t, 6)[row]),
            makes,
            schemas,
            check_digit_exceptions,
        })
    }

    /// One decode schema: its QC flag + pattern rows (via the
    /// ranges index; no scan). Cached across decodes.
    pub fn schema_record(&self, schema_id: i64) -> Option<Arc<SchemaRecord>> {
        if let Some(rec) = self.decode_cache.read().unwrap().schemas.get(&schema_id) {
            return Some(rec.clone());
        }
        let rec = Arc::new(self.load_schema_record(schema_id)?);
        self.decode_cache
            .write()
            .unwrap()
            .schemas
            .insert(schema_id, rec.clone());
        Some(rec)
    }

    fn load_schema_record(&self, schema_id: i64) -> Option<SchemaRecord> {
        let meta = self.table(21)?;
        let (mstart, _) = self.range(21, schema_id as f64, -1.0)?;
        let to_be_qced = f64_col(&meta, 1)[mstart] != 0.0;
        // A schema with no patterns has no range entry (the
        // builder only logs non-empty blocks) — answer empty
        // instead of falling back to a full patterns scan.
        if self.range(6, schema_id as f64, -1.0).is_none() {
            return Some(SchemaRecord {
                id: schema_id,
                to_be_qced,
                patterns: Vec::new(),
            });
        }
        let patterns = self
            .patterns_for_schema(schema_id as f64)
            .into_iter()
            .map(
                |(id, keys, element_id, attribute_id, resolved, is_null, changed_ms)| PatternRow {
                    id: id as i64,
                    keys,
                    element_id: element_id as i64,
                    attribute_id,
                    resolved: if is_null { None } else { Some(resolved) },
                    changed_on: opt_ms(changed_ms),
                },
            )
            .collect();
        Some(SchemaRecord {
            id: schema_id,
            to_be_qced,
            patterns,
        })
    }

    /// EngineModelPattern rows for one engine model key
    /// (lower(trim(EngineModel.Name))).
    pub fn engine_patterns(&self, key: &str) -> Vec<EngineModelPatternDef> {
        let Some(t) = self.table(16) else {
            return Vec::new();
        };
        rows_where_text_eq(&t, 0, key)
            .into_iter()
            .map(|row| EngineModelPatternDef {
                element_id: f64_col(&t, 1)[row] as i64,
                attribute_id: text_col(&t, 2).value_at(row).to_string(),
                resolved: opt_text(&t, 3, 5, row),
                changed_on: opt_ms(f64_col(&t, 4)[row]),
            })
            .collect()
    }

    /// Makes of a model, from the schema bucket that set it
    /// (mirror of VpicStore.getModelMakes; `buckets_schema` is
    /// core.buckets.schema, the bucket modulus).
    pub fn model_makes(
        &self,
        schema_id: i64,
        model_id: i64,
        buckets_schema: i64,
    ) -> Vec<(i64, String)> {
        let Some(t) = self.table(7) else {
            return Vec::new();
        };
        let bucket = schema_id.rem_euclid(buckets_schema) as f64;
        match self.range(7, bucket, model_id as f64) {
            Some((s, n)) => (s..s + n)
                .map(|r| {
                    (
                        f64_col(&t, 2)[r] as i64,
                        text_col(&t, 3).value_at(r).to_string(),
                    )
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// Spec schemas of the given makes (mirror of
    /// VpicStore.getSpecSchemas: dedup makes, bucket order).
    /// Cached across decodes, keyed by the make-id list.
    pub fn spec_schemas(&self, make_ids: &[i64]) -> Arc<Vec<SpecSchema>> {
        if let Some(specs) = self.decode_cache.read().unwrap().specs.get(make_ids) {
            return specs.clone();
        }
        let specs = Arc::new(self.load_spec_schemas(make_ids));
        self.decode_cache
            .write()
            .unwrap()
            .specs
            .insert(make_ids.to_vec(), specs.clone());
        specs
    }

    fn load_spec_schemas(&self, make_ids: &[i64]) -> Vec<SpecSchema> {
        let mut seen: HashSet<i64> = HashSet::new();
        let mut out: Vec<SpecSchema> = Vec::new();
        let (Some(t20), Some(t10), Some(t11), Some(t9), Some(t8)) = (
            self.table(20),
            self.table(10),
            self.table(11),
            self.table(9),
            self.table(8),
        ) else {
            return Vec::new();
        };
        for &make_id in make_ids {
            if !seen.insert(make_id) {
                continue;
            }
            let Some((s, n)) = self.range(20, make_id as f64, -1.0) else {
                continue;
            };
            for row in s..s + n {
                let schema_id = f64_col(&t20, 0)[row] as i64;
                let model_ids = match self.range(10, schema_id as f64, -1.0) {
                    Some((s2, n2)) => (s2..s2 + n2).map(|r| f64_col(&t10, 1)[r] as i64).collect(),
                    None => Vec::new(),
                };
                let years = match self.range(11, schema_id as f64, -1.0) {
                    Some((s2, n2)) => (s2..s2 + n2).map(|r| f64_col(&t11, 1)[r] as i64).collect(),
                    None => Vec::new(),
                };
                // Groups, ordered by their stored group_seq.
                let mut groups_map: HashMap<i64, (i64, SpecPatternGroup)> = HashMap::new();
                if let Some((s2, n2)) = self.range(9, schema_id as f64, -1.0) {
                    for r in s2..s2 + n2 {
                        let gid = f64_col(&t9, 1)[r] as i64;
                        let gseq = f64_col(&t9, 4)[r] as i64;
                        let g = groups_map.entry(gid).or_insert_with(|| {
                            (
                                gseq,
                                SpecPatternGroup {
                                    id: gid,
                                    keys: Vec::new(),
                                    values: Vec::new(),
                                },
                            )
                        });
                        g.1.keys.push((
                            f64_col(&t9, 2)[r] as i64,
                            text_col(&t9, 3).value_at(r).to_string(),
                        ));
                    }
                }
                if let Some((s2, n2)) = self.range(8, schema_id as f64, -1.0) {
                    for r in s2..s2 + n2 {
                        let gid = f64_col(&t8, 2)[r] as i64;
                        let gseq = f64_col(&t8, 8)[r] as i64;
                        let g = groups_map.entry(gid).or_insert_with(|| {
                            (
                                gseq,
                                SpecPatternGroup {
                                    id: gid,
                                    keys: Vec::new(),
                                    values: Vec::new(),
                                },
                            )
                        });
                        g.1.values.push((
                            f64_col(&t8, 3)[r] as i64,
                            text_col(&t8, 4).value_at(r).to_string(),
                            opt_text(&t8, 5, 6, r),
                            opt_ms(f64_col(&t8, 7)[r]),
                        ));
                    }
                }
                let mut groups: Vec<(i64, SpecPatternGroup)> = groups_map.into_values().collect();
                groups.sort_by_key(|(seq, _)| *seq);
                out.push(SpecSchema {
                    id: schema_id,
                    make_id,
                    vehicle_type_id: opt_i(f64_col(&t20, 2)[row]),
                    to_be_qced: f64_col(&t20, 3)[row] != 0.0,
                    model_ids,
                    years,
                    groups: groups.into_iter().map(|(_, g)| g).collect(),
                });
            }
        }
        out
    }

    /// Valid chars of one (wmi, model year): (position, char set)
    /// pairs from WMIYearValidChars, via the ranges index.
    pub fn valid_chars(&self, wmi: &str, year: i64) -> Vec<(i64, String)> {
        let Some(t) = self.table(12) else {
            return Vec::new();
        };
        match text_col(&t, 0)
            .code_of(wmi)
            .and_then(|c| self.range(12, c as f64, year as f64))
        {
            Some((s, n)) => (s..s + n)
                .map(|r| {
                    (
                        f64_col(&t, 2)[r] as i64,
                        text_col(&t, 3).value_at(r).to_string(),
                    )
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// Model year for a VIN descriptor (vpic.VinDescriptor).
    pub fn descriptor_year(&self, descriptor: &str) -> Option<i64> {
        let t = self.table(17)?;
        let rows = rows_where_text_eq(&t, 0, descriptor);
        rows.first().map(|&r| f64_col(&t, 1)[r] as i64)
    }
}

// ---------------------------------------------------------------------
// decodeVin driver (port of src/vpic/decode.ts)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct DecodedElement {
    #[serde(rename = "elementId")]
    pub element_id: i64,
    pub variable: String,
    pub code: Option<String>,
    #[serde(rename = "groupName")]
    pub group_name: Option<String>,
    #[serde(rename = "dataType")]
    pub data_type: Option<String>,
    pub value: Option<String>,
    #[serde(rename = "attributeId")]
    pub attribute_id: Option<String>,
    pub source: Option<String>,
    #[serde(rename = "patternId")]
    pub pattern_id: Option<i64>,
    #[serde(rename = "vinSchemaId")]
    pub vin_schema_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DecodeResult {
    pub vin: String,
    #[serde(rename = "dumpVersion")]
    pub dump_version: String,
    #[serde(rename = "manufacturerId")]
    pub manufacturer_id: Option<String>,
    pub elements: Vec<DecodedElement>,
}

pub struct DecodeOptions {
    /// Model year supplied by the caller (the `year` parameter).
    pub model_year: Option<i64>,
    /// "Now" as epoch millis (the TS port takes a Date).
    pub now_ms: f64,
}

fn group_order(name: &str) -> i64 {
    match name {
        "" => 0,
        "General" => 1,
        "Exterior / Body" => 2,
        "Exterior / Dimension" => 3,
        "Exterior / Truck" => 4,
        "Exterior / Trailer" => 5,
        "Exterior / Wheel tire" => 6,
        "Exterior / Motorcycle" => 7,
        "Exterior / Bus" => 8,
        "Interior" => 9,
        "Interior / Seat" => 10,
        "Mechanical / Transmission" => 11,
        "Mechanical / Drivetrain" => 12,
        "Mechanical / Brake" => 13,
        "Mechanical / Battery" => 14,
        "Mechanical / Battery / Charger" => 15,
        "Engine" => 16,
        "Passive Safety System" => 17,
        "Passive Safety System / Air Bag Location" => 18,
        "Active Safety System" => 19,
        "Active Safety System / Maintaining Safe Distance" => 20,
        "Active Safety System / Forward Collision Prevention" => 21,
        "Active Safety System / Lane and Side Assist" => 22,
        "Active Safety System / Backing Up and Parking" => 23,
        "Active Safety System / 911 Notification" => 24,
        "Active Safety System / Lighting Technologies" => 25,
        "Internal" => 26,
        _ => 99,
    }
}

fn error_value(core: &CoreData, codes: Option<&str>) -> i64 {
    let Some(codes) = codes else { return 0 };
    let list = format!(",{codes},");
    core.error_codes
        .iter()
        .filter(|e| list.contains(&format!(",{},", e.id)))
        .map(|e| e.weight.map(|w| w as i64).unwrap_or(0))
        .sum()
}

struct PassScore {
    pass: i64,
    error_value: i64,
    elements_weight: Option<i64>,
    patterns: Option<i64>,
    model_year: Option<i64>,
}

fn score_pass(core: &CoreData, pass: i64, items: &[DecodingItem], year: Option<i64>) -> PassScore {
    let elements = core.element_map();
    let codes = items
        .iter()
        .find(|d| d.element_id == 143)
        .and_then(|d| d.value.clone());
    let mut weighted: HashMap<i64, i64> = HashMap::new();
    for d in items {
        let weight = elements.get(&d.element_id).and_then(|e| e.weight);
        if !d.value.as_deref().unwrap_or("").is_empty() {
            if let Some(w) = weight {
                weighted.insert(d.element_id, w as i64);
            }
        }
    }
    let patterns = items
        .iter()
        .filter(|d| {
            (d.source == "Pattern"
                || d.source == "EngineModelPattern"
                || d.source == "Formula Pattern")
                && !["", "Not Applicable"].contains(&d.value.as_deref().unwrap_or(""))
        })
        .count() as i64;
    let my_item = items.iter().find(|d| d.element_id == 29);
    let my = my_item.and_then(|d| pg_int(d.value.as_deref()));
    PassScore {
        pass,
        error_value: error_value(core, codes.as_deref()),
        elements_weight: if weighted.is_empty() {
            None
        } else {
            Some(weighted.values().sum())
        },
        patterns: if patterns > 0 { Some(patterns) } else { None },
        model_year: my.map(|m| m + if year == Some(m) { 10000 } else { 0 }),
    }
}

/// ORDER BY ErrorValue DESC, ElementsWeight DESC, Patterns DESC,
/// ModelYear DESC (NULLs first).
fn compare_scores(a: &PassScore, b: &PassScore) -> std::cmp::Ordering {
    b.error_value
        .cmp(&a.error_value)
        .then_with(|| nulls_first_desc_number(a.elements_weight, b.elements_weight))
        .then_with(|| nulls_first_desc_number(a.patterns, b.patterns))
        .then_with(|| nulls_first_desc_number(a.model_year, b.model_year))
        .then_with(|| a.pass.cmp(&b.pass))
}

fn schemas_of_wmi_in_year(wmi: Option<&WmiRecord>, year: i64) -> usize {
    match wmi {
        None => 0,
        Some(w) => w
            .schemas
            .iter()
            .filter(|(_, from, to)| year >= *from && year <= to.unwrap_or(2999))
            .count(),
    }
}

/// Decode one VIN offline. Mirror of `decodeVin` in
/// src/vpic/decode.ts; output shape is the TS `DecodeResult`.
/// The year plan `decode_vin` computes before loading any
/// schema: descriptor year, rule year (+ its 30-year-older twin
/// when inconclusive), the candidate years, and the WMI schema
/// ids whose year range covers a candidate year. Extracted from
/// `decode_vin` so other front-ends (the WASM build) can know
/// exactly which pattern shards a decode will consult — the
/// decoder itself loads precisely `schema_ids`, no more.
pub struct YearPlan {
    pub dmy: Option<i64>,
    pub rmy: Option<i64>,
    pub omy: Option<i64>,
    pub conclusive: bool,
    pub candidate_years: Vec<Option<i64>>,
    pub schema_ids: Vec<i64>,
}

pub fn plan_years(
    snap: &Snapshot,
    vin: &str,
    wmi: Option<&WmiRecord>,
    year: Option<i64>,
    now_year: i64,
) -> YearPlan {
    let v_limit = now_year + 2;
    let descriptor = vin_descriptor(vin);
    let dmy = snap.descriptor_year(&descriptor);
    let mut rmy: Option<i64> = None;
    let mut omy: Option<i64> = None;
    let mut conclusive = true;
    if !(dmy.map(|d| d >= 1980 && d <= v_limit).unwrap_or(false)) {
        let wmi_info = wmi
            .filter(|w| w.wmi == vin_wmi(vin))
            .map(|w| (w.vehicle_type_id, w.truck_type_id));
        rmy = vin_model_year2(vin, wmi_info, now_year);
        if let Some(r) = rmy {
            if r < 0 {
                omy = Some(-r - 30);
                rmy = Some(-r);
                conclusive = false;
            }
        }
        if conclusive {
            if let Some(r) = rmy {
                let mut alt_my: Option<i64> = None;
                if r >= 1980 && r <= v_limit - 30 {
                    alt_my = Some(r + 30);
                } else if r >= 1980 + 30 && r <= v_limit {
                    alt_my = Some(r - 30);
                }
                if let Some(alt) = alt_my {
                    if alt != r {
                        let cnt1 = schemas_of_wmi_in_year(wmi, r);
                        let cnt2 = schemas_of_wmi_in_year(wmi, alt);
                        if cnt1 == 0 && cnt2 > 0 {
                            rmy = Some(alt);
                        }
                    }
                }
            }
        }
    }
    let mut candidate_years: Vec<Option<i64>> = Vec::new();
    if dmy.map(|d| d >= 1980 && d <= v_limit).unwrap_or(false) {
        candidate_years.push(dmy);
    } else {
        candidate_years.push(rmy);
        if omy.is_some() {
            candidate_years.push(omy);
        }
        if let Some(y) = year {
            if y >= 1980 && y <= v_limit {
                candidate_years.push(Some(y));
            }
        }
    }
    let mut schema_ids: Vec<i64> = Vec::new();
    if let Some(w) = wmi {
        for (id, from, to) in &w.schemas {
            let in_range = candidate_years
                .iter()
                .any(|y| y.is_none() || (y.unwrap() >= *from && y.unwrap() <= to.unwrap_or(2999)));
            if in_range {
                schema_ids.push(*id);
            }
        }
    }
    YearPlan {
        dmy,
        rmy,
        omy,
        conclusive,
        candidate_years,
        schema_ids,
    }
}

/// The schema ids `decode_vin` will consult for this VIN — the
/// fetch plan for lazily loaded pattern shards (WASM build).
pub fn planned_schema_ids(snap: &Snapshot, raw_vin: &str, options: &DecodeOptions) -> Vec<i64> {
    let vin = raw_vin.trim().to_uppercase();
    let now_year: i64 = fmt_ts(options.now_ms)[..4].parse().unwrap_or(1970);
    let wmi = snap.wmi_record(&vin_wmi(&vin));
    plan_years(snap, &vin, wmi.as_deref(), options.model_year, now_year).schema_ids
}

pub fn decode_vin(
    snap: &Snapshot,
    raw_vin: &str,
    options: &DecodeOptions,
) -> Result<DecodeResult, String> {
    let core = snap.core_data()?;
    let now_ms = options.now_ms;
    let now_year: i64 = fmt_ts(now_ms)[..4].parse().unwrap_or(1970);
    let year = options.model_year;
    let vin = raw_vin.trim().to_uppercase();
    if vin.chars().count() > 17 {
        return Err("VIN longer than 17 characters".to_string());
    }

    let var_wmi = vin_wmi(&vin);
    let wmi = snap.wmi_record(&var_wmi);
    let v_limit = now_year + 2;

    // Plan the passes first (only needs the WMI record).
    let descriptor = vin_descriptor(&vin);
    let plan = plan_years(snap, &vin, wmi.as_deref(), year, now_year);
    let dmy = plan.dmy;
    let rmy = plan.rmy;
    let omy = plan.omy;
    let conclusive = plan.conclusive;

    let mut schemas: HashMap<i64, Arc<SchemaRecord>> = HashMap::new();
    for id in &plan.schema_ids {
        if let Some(rec) = snap.schema_record(*id) {
            schemas.insert(*id, rec);
        }
    }

    let ctx = core::CoreContext {
        snap,
        core: core.as_ref(),
        wmi: wmi.as_deref(),
        schemas: &schemas,
        now_ms,
    };

    let mut passes: HashMap<i64, Vec<DecodingItem>> = HashMap::new();
    let run =
        |passes: &mut HashMap<i64, Vec<DecodingItem>>, input: core::CorePassInput| -> String {
            let result = core::spvindecode_core(&input, &ctx);
            passes.insert(input.pass, result.items);
            result.return_code
        };

    let mut model_year_source = "***X*|Y".to_string();

    if dmy.map(|d| d >= 1980 && d <= v_limit).unwrap_or(false) {
        run(
            &mut passes,
            core::CorePassInput {
                pass: 1,
                model_year: dmy,
                vin: vin.clone(),
                model_year_source: descriptor.clone(),
                conclusive: true,
                error12: year.is_some() && year != dmy,
            },
        );
    } else {
        let mut do3and4 = true;
        if let Some(y) = year {
            if y >= 1980 && y <= v_limit {
                if Some(y) == rmy || Some(y) == omy {
                    do3and4 = true;
                } else {
                    model_year_source = y.to_string();
                    let rc = run(
                        &mut passes,
                        core::CorePassInput {
                            pass: 2,
                            model_year: Some(y),
                            vin: vin.clone(),
                            model_year_source: model_year_source.clone(),
                            conclusive: true,
                            error12: true,
                        },
                    );
                    do3and4 = rc.contains(" 8 ") && rmy.is_some();
                }
            }
        }
        if do3and4 {
            run(
                &mut passes,
                core::CorePassInput {
                    pass: 3,
                    model_year: rmy,
                    vin: vin.clone(),
                    model_year_source: model_year_source.clone(),
                    conclusive,
                    error12: year.is_some() && rmy.is_some() && year != rmy,
                },
            );
            if omy.is_some() {
                run(
                    &mut passes,
                    core::CorePassInput {
                        pass: 4,
                        model_year: omy,
                        vin: vin.clone(),
                        model_year_source: model_year_source.clone(),
                        conclusive,
                        error12: year.is_some() && year != omy,
                    },
                );
            }
        }
    }

    // Best pass
    let mut scores: Vec<PassScore> = passes
        .iter()
        .map(|(pass, items)| score_pass(&core, *pass, items, year))
        .collect();
    scores.sort_by(compare_scores);
    let best = scores.first().map(|s| s.pass);
    let mut items: Vec<DecodingItem> = best
        .and_then(|p| passes.get(&p).cloned())
        .unwrap_or_default();

    // Items of schemas still to be QC'd are dropped
    let qc_sources = ["pattern", "formula", "enginem", "convers"];
    for d in items.iter_mut() {
        let schema = d.vin_schema_id.and_then(|id| schemas.get(&id));
        if let Some(schema) = schema {
            if schema.to_be_qced {
                let prefix: String = d.source.chars().take(7).collect::<String>().to_lowercase();
                if qc_sources.contains(&prefix.as_str()) {
                    d.to_be_qced = Some(true);
                }
            }
        }
    }
    items.retain(|d| d.to_be_qced != Some(true));

    // Resolve lookup placeholders
    for d in items.iter_mut() {
        if d.value.as_deref() == Some("XXX") {
            d.value = d.resolved.clone();
        }
    }

    let clean = |v: &Option<String>| -> Option<String> {
        v.as_ref().map(|s| s.replace(['\t', '\r', '\n'], " "))
    };

    let mut sorted_elements: Vec<&ElementDef> = core
        .elements
        .iter()
        .filter(|e| !e.decode.as_deref().unwrap_or("").is_empty() && !e.is_private)
        .collect();
    sorted_elements.sort_by(|a, b| {
        group_order(a.group_name.as_deref().unwrap_or(""))
            .cmp(&group_order(b.group_name.as_deref().unwrap_or("")))
            .then(a.id.cmp(&b.id))
    });

    let mut elements: Vec<DecodedElement> = Vec::new();
    for e in sorted_elements {
        let mut matches: Vec<&DecodingItem> =
            items.iter().filter(|d| d.element_id == e.id).collect();
        matches.sort_by_key(|m| std::cmp::Reverse(m.seq));
        if matches.is_empty() {
            elements.push(DecodedElement {
                element_id: e.id,
                variable: e.name.clone(),
                code: e.code.clone(),
                group_name: e.group_name.clone(),
                data_type: e.data_type.clone(),
                value: None,
                attribute_id: None,
                source: None,
                pattern_id: None,
                vin_schema_id: None,
            });
            continue;
        }
        for d in matches {
            elements.push(DecodedElement {
                element_id: e.id,
                variable: e.name.clone(),
                code: e.code.clone(),
                group_name: e.group_name.clone(),
                data_type: e.data_type.clone(),
                value: clean(&d.value),
                attribute_id: d.attribute_id.clone(),
                source: Some(d.source.clone()),
                pattern_id: d.pattern_id,
                vin_schema_id: d.vin_schema_id,
            });
        }
    }

    let manufacturer_id = items
        .iter()
        .find(|d| d.element_id == 157)
        .and_then(|d| d.value.clone());
    Ok(DecodeResult {
        vin,
        dump_version: core.dump_version.clone(),
        manufacturer_id,
        elements,
    })
}
