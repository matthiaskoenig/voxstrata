//! A vessel set written by the Julia tree generator: the Arrow files of its trees in `graphs/` or
//! flat in the set's directory, and the build record (`build_info.toml`) whose hashes are checked
//! before any file is read.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use contracts::GeometryFile;
use contracts::model::Quantity;

use crate::GeometryError;
use crate::provenance::file_record;
use crate::units::Unit;

/// The Arrow files a vessel set must hold. `B.arrow` (the bile tree) is read when present.
const REQUIRED_ARROW: [&str; 4] = ["A.arrow", "P.arrow", "V.arrow", "T.arrow"];
const OPTIONAL_ARROW: [&str; 1] = ["B.arrow"];

/// A vessel set on disk, in one of its two layouts.
#[derive(Debug, Clone)]
pub struct VesselSet {
    /// The directory the set was located from.
    pub dir: PathBuf,
    /// The directory of the Arrow files: `dir/graphs` or `dir` itself.
    pub arrow_dir: PathBuf,
    /// The build record found next to the Arrow files, if there is one, with its path.
    pub build_info: Option<(PathBuf, BuildInfo)>,
}

/// A file as the build record states it: its name, size and SHA-256.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    /// The last component of the recorded path.
    pub file_name: String,
    /// The recorded size in bytes.
    pub bytes: u64,
    /// The recorded SHA-256, lowercase hex.
    pub sha256: String,
}

/// The parts of `build_info.toml` the importer uses. The file is the generator's record, not our
/// contract: every other table in it is ignored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BuildInfo {
    /// The recorded output files by their key (`A`, `B`, `P`, `V`, `T`, `pressure_field`,
    /// `pressure_surface`).
    pub outputs: BTreeMap<String, Recorded>,
    /// The hull files the build read (`inputs.mesh`).
    pub mesh_input: Vec<Recorded>,
    /// The values the record states, each in its reference unit and named by its key without
    /// the unit suffixes, as the columns are: the `liver_parameters`
    /// (`pressures_mmHg.root_mmHg.A` is `pressures.root.A` in Pa), the scaling of each tree
    /// (`outputs.A.scaling.p_root_mmHg` is `scaling.A.p_root` in Pa, `radius_factor` stays
    /// `scaling.A.radius_factor`) and the corners of the hull (`mesh.lo` and `mesh.hi` are
    /// `hull.lo.x` to `hull.hi.z` in um).
    pub params: BTreeMap<String, Quantity>,
}

impl VesselSet {
    /// Locates the Arrow files of the set in `dir`: in `dir/graphs` or in `dir`. Both is refused,
    /// naming both files, and so is neither. The build record is read from the Arrow directory
    /// when it has one.
    pub fn locate(dir: &Path) -> Result<VesselSet, GeometryError> {
        let in_graphs = dir.join("graphs");
        let nested = in_graphs.join("A.arrow").is_file();
        let flat = dir.join("A.arrow").is_file();
        let arrow_dir = match (nested, flat) {
            (true, true) => {
                return Err(GeometryError::Invalid(format!(
                    "the vessel set '{}' holds A.arrow twice, '{}' and '{}'; keep one layout",
                    dir.display(),
                    in_graphs.join("A.arrow").display(),
                    dir.join("A.arrow").display()
                )));
            }
            (true, false) => in_graphs,
            (false, true) => dir.to_path_buf(),
            (false, false) => {
                return Err(GeometryError::Invalid(format!(
                    "no A.arrow in '{}' or in '{}': not a vessel set",
                    dir.display(),
                    in_graphs.display()
                )));
            }
        };
        let info_path = arrow_dir.join("build_info.toml");
        let build_info = if info_path.is_file() {
            let text = std::fs::read_to_string(&info_path)
                .map_err(|e| GeometryError::Invalid(format!("'{}': {e}", info_path.display())))?;
            let info = BuildInfo::parse(&text)
                .map_err(|e| GeometryError::Invalid(format!("'{}': {e}", info_path.display())))?;
            Some((info_path, info))
        } else {
            None
        };
        Ok(VesselSet {
            dir: dir.to_path_buf(),
            arrow_dir,
            build_info,
        })
    }

    /// Checks the files of the set against the build record and returns the records of the files
    /// read: the build record itself where the set has one, the Arrow files (`B.arrow` only if
    /// present) and every other recorded file (outputs and hulls) that exists in the Arrow
    /// directory or in the set's directory. A file whose size or hash differs from the record is
    /// refused, naming the file and both hashes; a required Arrow file that is missing is refused
    /// too.
    pub fn verify(&self) -> Result<Vec<GeometryFile>, GeometryError> {
        let recorded: Vec<&Recorded> = self
            .build_info
            .iter()
            .flat_map(|(_, b)| b.outputs.values().chain(b.mesh_input.iter()))
            .collect();
        let find = |name: &str| -> Option<PathBuf> {
            [&self.arrow_dir, &self.dir]
                .into_iter()
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        };

        let mut names: Vec<&str> = Vec::new();
        for name in REQUIRED_ARROW {
            if !self.arrow_dir.join(name).is_file() {
                return Err(GeometryError::Invalid(format!(
                    "'{}' is missing in the vessel set '{}'",
                    name,
                    self.arrow_dir.display()
                )));
            }
            names.push(name);
        }
        names.extend(
            OPTIONAL_ARROW
                .into_iter()
                .filter(|n| self.arrow_dir.join(n).is_file()),
        );
        for r in &recorded {
            if !names.contains(&r.file_name.as_str()) {
                names.push(r.file_name.as_str());
            }
        }

        // The build record first: it is read before any other file.
        let mut records = match &self.build_info {
            Some((path, _)) => vec![file_record(path)?],
            None => Vec::new(),
        };
        for name in names {
            let Some(path) = find(name) else { continue };
            let record = file_record(&path)?;
            if let Some(r) = recorded.iter().find(|r| {
                r.file_name == name && (r.bytes != record.bytes || r.sha256 != record.sha256)
            }) {
                return Err(GeometryError::Mismatch {
                    file: path.display().to_string(),
                    recorded_bytes: r.bytes,
                    recorded_sha256: r.sha256.clone(),
                    found_bytes: record.bytes,
                    found_sha256: record.sha256,
                });
            }
            if !records.iter().any(|x: &GeometryFile| x.path == record.path) {
                records.push(record);
            }
        }
        Ok(records)
    }
}

/// The unit suffixes of the keys of the build record and the unit each states, matched longest
/// first. `_Pa_s` is not a column suffix (the generator writes it only in this record), so it is
/// kept here and not in `units::unit_from_column`, which yields a parsed unit and no string.
const KEY_SUFFIXES: &[(&str, &str)] = &[
    ("_L_per_mmHg_min", "L/(mmHg*min)"),
    ("_L_per_min", "L/min"),
    ("_mmHg", "mmHg"),
    ("_Pa_s", "Pa*s"),
    ("_mm", "mm"),
    ("_L", "L"),
];

/// The endings of the names of dimensionless values: a fraction, a factor, a ratio. Unlike a unit
/// suffix they are part of the name and stay in the key.
const DIMENSIONLESS: &[&str] = &["_fraction", "_factor", "_ratio"];

/// A flattened key of the record without the unit suffixes of its segments, and the unit it
/// states: the suffix of its deepest segment that has one, or `1` where its last segment ends in
/// a dimensionless name. `None` for a key that states no unit.
fn split_key(key: &str) -> (String, Option<&'static str>) {
    let mut unit = None;
    let segments: Vec<&str> = key
        .split('.')
        .map(|segment| {
            let suffix = KEY_SUFFIXES
                .iter()
                .filter(|(suffix, _)| segment.len() > suffix.len() && segment.ends_with(suffix))
                .max_by_key(|(suffix, _)| suffix.len());
            match suffix {
                Some(&(suffix, u)) => {
                    unit = Some(u);
                    &segment[..segment.len() - suffix.len()]
                }
                None => segment,
            }
        })
        .collect();
    let leaf = segments.last().copied().unwrap_or_default();
    if DIMENSIONLESS.iter().any(|d| leaf.ends_with(d)) {
        unit = Some("1");
    }
    (segments.join("."), unit)
}

fn invalid(message: impl Into<String>) -> GeometryError {
    GeometryError::Invalid(message.into())
}

/// The number at `key`, refused if it is no number or not finite: the store holds finite
/// values only.
fn number(key: &str, v: &toml::Value) -> Result<f64, GeometryError> {
    let x = match v {
        toml::Value::Float(f) => *f,
        toml::Value::Integer(i) => *i as f64,
        _ => return Err(invalid(format!("'{key}' is not a number"))),
    };
    if !x.is_finite() {
        return Err(invalid(format!("'{key}' is {x}, not a finite number")));
    }
    Ok(x)
}

/// The values of the record as they are collected, with the key of the record each came from,
/// so two keys that are one name without their suffixes are refused by both keys.
#[derive(Default)]
struct Values {
    values: BTreeMap<String, Quantity>,
    from: HashMap<String, String>,
}

impl Values {
    /// Adds the value `value` in `unit` of the record's key `key` as `name`, converted to its
    /// reference unit.
    fn add(
        &mut self,
        name: String,
        key: &str,
        value: f64,
        unit: &str,
    ) -> Result<(), GeometryError> {
        let unit = Unit::parse(unit).map_err(|e| invalid(format!("{key}: {e}")))?;
        if let Some(other) = self.from.insert(name.clone(), key.to_string()) {
            return Err(invalid(format!(
                "'{other}' and '{key}' are both the value '{name}' without their unit suffixes"
            )));
        }
        self.values.insert(
            name,
            Quantity {
                value: unit.to_reference(value),
                unit: unit.reference_name().to_string(),
            },
        );
        Ok(())
    }

    /// Adds the value of the record's key `key`, whose last part `leaf` (a flattened key) states
    /// its unit, as `prefix` and `leaf` without its unit suffixes.
    fn add_key(
        &mut self,
        prefix: &str,
        key: &str,
        leaf: &str,
        v: &toml::Value,
    ) -> Result<(), GeometryError> {
        let value = number(key, v)?;
        let (name, unit) = split_key(leaf);
        let unit = unit.ok_or_else(|| {
            invalid(format!(
                "{key}: the key states no unit (a suffix such as _mm, _mmHg, _L or _L_per_min, \
                 or a dimensionless name ending in _fraction, _factor or _ratio)"
            ))
        })?;
        self.add(format!("{prefix}{name}"), key, value, unit)
    }
}

/// Adds every value of the table `table` of `liver_parameters`, at the flattened key `prefix`.
fn flatten(prefix: &str, table: &toml::Table, out: &mut Values) -> Result<(), GeometryError> {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if let toml::Value::Table(t) = v {
            flatten(&key, t, out)?;
        } else {
            out.add_key("", &format!("liver_parameters.{key}"), &key, v)?;
        }
    }
    Ok(())
}

fn recorded(key: &str, t: &toml::Table) -> Result<Recorded, GeometryError> {
    let field = |name: &str| {
        t.get(name)
            .ok_or_else(|| invalid(format!("{key}: no '{name}' recorded")))
    };
    let path = field("path")?
        .as_str()
        .ok_or_else(|| invalid(format!("{key}.path is not a string")))?;
    let file_name = Path::new(path)
        .file_name()
        .ok_or_else(|| invalid(format!("{key}.path '{path}' names no file")))?
        .to_string_lossy()
        .into_owned();
    let bytes = field("bytes")?
        .as_integer()
        .and_then(|b| u64::try_from(b).ok())
        .ok_or_else(|| invalid(format!("{key}.bytes is not a size")))?;
    let sha256 = field("sha256")?
        .as_str()
        .ok_or_else(|| invalid(format!("{key}.sha256 is not a string")))?
        .to_ascii_lowercase();
    Ok(Recorded {
        file_name,
        bytes,
        sha256,
    })
}

fn corner(key: &str, v: &toml::Value) -> Result<[f64; 3], GeometryError> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or_else(|| invalid(format!("{key} is not three numbers")))?;
    Ok([
        number(key, &a[0])?,
        number(key, &a[1])?,
        number(key, &a[2])?,
    ])
}

impl BuildInfo {
    /// Reads the text of a `build_info.toml`. A `liver_parameters` or scaling key whose unit the
    /// unit table does not hold, or that states none, a value that is not a finite number, two
    /// keys that are one name without their unit suffixes and a hull in a unit that is no length
    /// are errors naming the keys.
    pub fn parse(text: &str) -> Result<BuildInfo, GeometryError> {
        let root: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| invalid(format!("not a TOML build record: {e}")))?;
        let mut info = BuildInfo::default();
        let mut values = Values::default();

        if let Some(toml::Value::Table(outputs)) = root.get("outputs") {
            for (name, v) in outputs {
                let toml::Value::Table(t) = v else { continue };
                let key = format!("outputs.{name}");
                // A tree has its file under `file`, a flat output (`pressure_field`) is the
                // record itself.
                match t.get("file") {
                    Some(toml::Value::Table(f)) => {
                        info.outputs
                            .insert(name.clone(), recorded(&format!("{key}.file"), f)?);
                    }
                    _ if t.contains_key("sha256") => {
                        info.outputs.insert(name.clone(), recorded(&key, t)?);
                    }
                    _ => {}
                }
                if let Some(toml::Value::Table(s)) = t.get("scaling") {
                    for (k, v) in s {
                        values.add_key(
                            &format!("scaling.{name}."),
                            &format!("{key}.scaling.{k}"),
                            k,
                            v,
                        )?;
                    }
                }
            }
        }

        if let Some(toml::Value::Table(p)) = root.get("liver_parameters") {
            flatten("", p, &mut values)?;
        }

        if let Some(toml::Value::Table(m)) = root.get("mesh")
            && let (Some(lo), Some(hi)) = (m.get("lo"), m.get("hi"))
        {
            let unit = m
                .get("length_unit")
                .and_then(|u| u.as_str())
                .ok_or_else(|| {
                    invalid("mesh.lo and mesh.hi are recorded without mesh.length_unit")
                })?;
            let length =
                Unit::parse(unit).map_err(|e| invalid(format!("mesh.length_unit: {e}")))?;
            if length.reference_name() != "um" {
                return Err(invalid(format!(
                    "mesh.length_unit '{unit}' is not a length"
                )));
            }
            for (corner_key, name, v) in [("mesh.lo", "lo", lo), ("mesh.hi", "hi", hi)] {
                let at = corner(corner_key, v)?;
                for (axis, x) in ["x", "y", "z"].into_iter().zip(at) {
                    values.add(format!("hull.{name}.{axis}"), corner_key, x, unit)?;
                }
            }
        }

        if let Some(toml::Value::Table(i)) = root.get("inputs")
            && let Some(toml::Value::Array(meshes)) = i.get("mesh")
        {
            for (n, m) in meshes.iter().enumerate() {
                let t = m
                    .as_table()
                    .ok_or_else(|| invalid(format!("inputs.mesh[{n}] is not a table")))?;
                info.mesh_input
                    .push(recorded(&format!("inputs.mesh[{n}]"), t)?);
            }
        }
        info.params = values.values;
        Ok(info)
    }
}
