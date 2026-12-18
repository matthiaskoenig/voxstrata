//! Reading Arrow IPC files into plain vectors: the column helpers the vessel reader and the
//! importers of the geometry share.
//!
//! The vessel files are not row-wise tables: every column carries its own number of valid
//! entries and is padded to the longest with nulls, so each column is read by dropping its nulls
//! rather than by walking rows.

use std::path::{Path, PathBuf};

use arrow::array::{
    Array, ArrayRef, ArrowPrimitiveType, AsArray, BooleanArray, FixedSizeListArray, Float64Array,
    Int64Array, PrimitiveArray, RecordBatch, StringArray,
};
use arrow::datatypes::{
    DataType, Float16Type, Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type,
    UInt8Type, UInt16Type, UInt32Type, UInt64Type,
};
use arrow::ipc::reader::FileReader;

/// What can go wrong reading an Arrow file. Every case names the file, and the column where
/// there is one.
#[derive(Debug, thiserror::Error)]
pub enum ArrowReadError {
    /// A file could not be opened.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// A file is not a well formed Arrow IPC file, or its contents do not fit together.
    #[error("{path}: {message}")]
    Arrow {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// A file does not have a column the reader needs.
    #[error("{path}: no column {column}")]
    MissingColumn {
        /// The file.
        path: PathBuf,
        /// The column that is missing.
        column: String,
    },
    /// A column has another type or width than the reader expects.
    #[error("{path}: column {column} has the type {found}, which the reader does not take there")]
    WrongType {
        /// The file.
        path: PathBuf,
        /// The column that has the wrong type.
        column: String,
        /// The type the column has.
        found: String,
    },
    /// A file holds no rows at all.
    #[error("{path}: no rows")]
    Empty {
        /// The file.
        path: PathBuf,
    },
}

/// How near zero a coordinate has to be, in mm, to be read as exactly zero. The generator writes
/// values such as `-1.49e-07` for a coordinate meant to sit on the box face at zero, and a
/// terminal must not fall outside the domain over a rounding error.
pub const SNAP_MM: f64 = 1e-6;

/// Every record batch of one Arrow IPC file.
pub fn read_batches(path: &Path) -> Result<Vec<RecordBatch>, ArrowReadError> {
    let file = std::fs::File::open(path).map_err(|source| ArrowReadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let reader = FileReader::try_new(file, None).map_err(|error| arrow_error(path, error))?;
    let mut batches = Vec::new();
    for batch in reader {
        batches.push(batch.map_err(|error| arrow_error(path, error))?);
    }
    if batches.iter().all(|batch| batch.num_rows() == 0) {
        return Err(ArrowReadError::Empty {
            path: path.to_path_buf(),
        });
    }
    Ok(batches)
}

/// The arrays of one column across every batch, or `None` when the column is not there.
pub fn column<'a>(batches: &'a [RecordBatch], name: &str) -> Option<Vec<&'a ArrayRef>> {
    batches
        .iter()
        .map(|batch| batch.column_by_name(name))
        .collect()
}

/// The arrays of one column the reader cannot do without.
pub fn require<'a>(
    batches: &'a [RecordBatch],
    name: &str,
    path: &Path,
) -> Result<Vec<&'a ArrayRef>, ArrowReadError> {
    column(batches, name).ok_or_else(|| ArrowReadError::MissingColumn {
        path: path.to_path_buf(),
        column: name.to_string(),
    })
}

/// Every valid entry of a `double` column.
pub fn floats(arrays: &[&ArrayRef], name: &str, path: &Path) -> Result<Vec<f64>, ArrowReadError> {
    let mut out = Vec::new();
    for array in arrays {
        let array = downcast::<Float64Array>(array, name, path)?;
        out.extend(
            (0..array.len())
                .filter(|&i| array.is_valid(i))
                .map(|i| array.value(i)),
        );
    }
    Ok(out)
}

/// Whether a column of this type holds numbers: an integer or a floating point type of any
/// width, the columns the importers read as data.
pub fn is_numeric(data_type: &DataType) -> bool {
    data_type.is_integer() || data_type.is_floating()
}

/// Every valid entry of a column of numbers ([`is_numeric`]) as `f64`. A `double` keeps its
/// bits; an integer beyond 2^53 is rounded to the nearest `f64`.
pub fn numbers(arrays: &[&ArrayRef], name: &str, path: &Path) -> Result<Vec<f64>, ArrowReadError> {
    fn valid<T: ArrowPrimitiveType>(
        array: &PrimitiveArray<T>,
        out: &mut Vec<f64>,
        to_f64: impl Fn(T::Native) -> f64,
    ) {
        out.extend(
            (0..array.len())
                .filter(|&i| array.is_valid(i))
                .map(|i| to_f64(array.value(i))),
        );
    }
    let mut out = Vec::new();
    for array in arrays {
        match array.data_type() {
            DataType::Float64 => valid(array.as_primitive::<Float64Type>(), &mut out, |x| x),
            DataType::Float32 => valid(array.as_primitive::<Float32Type>(), &mut out, f64::from),
            DataType::Float16 => valid(array.as_primitive::<Float16Type>(), &mut out, f64::from),
            DataType::Int8 => valid(array.as_primitive::<Int8Type>(), &mut out, f64::from),
            DataType::Int16 => valid(array.as_primitive::<Int16Type>(), &mut out, f64::from),
            DataType::Int32 => valid(array.as_primitive::<Int32Type>(), &mut out, f64::from),
            DataType::Int64 => valid(array.as_primitive::<Int64Type>(), &mut out, |x| x as f64),
            DataType::UInt8 => valid(array.as_primitive::<UInt8Type>(), &mut out, f64::from),
            DataType::UInt16 => valid(array.as_primitive::<UInt16Type>(), &mut out, f64::from),
            DataType::UInt32 => valid(array.as_primitive::<UInt32Type>(), &mut out, f64::from),
            DataType::UInt64 => valid(array.as_primitive::<UInt64Type>(), &mut out, |x| x as f64),
            other => {
                return Err(ArrowReadError::WrongType {
                    path: path.to_path_buf(),
                    column: name.to_string(),
                    found: other.to_string(),
                });
            }
        }
    }
    Ok(out)
}

/// Every valid entry of an `int64` column.
pub fn ints(arrays: &[&ArrayRef], name: &str, path: &Path) -> Result<Vec<i64>, ArrowReadError> {
    let mut out = Vec::new();
    for array in arrays {
        let array = downcast::<Int64Array>(array, name, path)?;
        out.extend(
            (0..array.len())
                .filter(|&i| array.is_valid(i))
                .map(|i| array.value(i)),
        );
    }
    Ok(out)
}

/// Every valid entry of a `string` column.
pub fn strings(
    arrays: &[&ArrayRef],
    name: &str,
    path: &Path,
) -> Result<Vec<String>, ArrowReadError> {
    let mut out = Vec::new();
    for array in arrays {
        let array = downcast::<StringArray>(array, name, path)?;
        out.extend(
            (0..array.len())
                .filter(|&i| array.is_valid(i))
                .map(|i| array.value(i).to_string()),
        );
    }
    Ok(out)
}

/// The first valid entry of a `bool` column, such as `is_inflow`, which has exactly one.
pub fn first_bool(arrays: &[&ArrayRef], name: &str, path: &Path) -> Result<bool, ArrowReadError> {
    for array in arrays {
        let array = downcast::<BooleanArray>(array, name, path)?;
        if let Some(i) = (0..array.len()).find(|&i| array.is_valid(i)) {
            return Ok(array.value(i));
        }
    }
    Err(ArrowReadError::Arrow {
        path: path.to_path_buf(),
        message: format!("{name} has no value"),
    })
}

/// Every valid entry of a `fixed_size_list<double>[3]` column, snapped onto zero near zero.
pub fn points(
    arrays: &[&ArrayRef],
    name: &str,
    path: &Path,
) -> Result<Vec<[f64; 3]>, ArrowReadError> {
    let mut out = Vec::new();
    for array in arrays {
        let list = fixed_size_list(array, 3, name, path)?;
        for i in 0..list.len() {
            if !list.is_valid(i) {
                continue;
            }
            let row = list.value(i);
            let row = downcast::<Float64Array>(&row, name, path)?;
            out.push([snap(row.value(0)), snap(row.value(1)), snap(row.value(2))]);
        }
    }
    Ok(out)
}

/// Every valid entry of a `fixed_size_list<int64>[2]` column.
pub fn pairs(
    arrays: &[&ArrayRef],
    name: &str,
    path: &Path,
) -> Result<Vec<[i64; 2]>, ArrowReadError> {
    let mut out = Vec::new();
    for array in arrays {
        let list = fixed_size_list(array, 2, name, path)?;
        for i in 0..list.len() {
            if !list.is_valid(i) {
                continue;
            }
            let row = list.value(i);
            let row = downcast::<Int64Array>(&row, name, path)?;
            out.push([row.value(0), row.value(1)]);
        }
    }
    Ok(out)
}

/// A column as a fixed size list of the expected width.
fn fixed_size_list<'a>(
    array: &'a ArrayRef,
    width: i32,
    name: &str,
    path: &Path,
) -> Result<&'a FixedSizeListArray, ArrowReadError> {
    let list = downcast::<FixedSizeListArray>(array, name, path)?;
    if list.value_length() != width {
        return Err(ArrowReadError::WrongType {
            path: path.to_path_buf(),
            column: name.to_string(),
            found: list.data_type().to_string(),
        });
    }
    Ok(list)
}

/// A column as the array type the reader expects, or an [`ArrowReadError::WrongType`] naming it.
fn downcast<'a, T: 'static>(
    array: &'a ArrayRef,
    name: &str,
    path: &Path,
) -> Result<&'a T, ArrowReadError> {
    array
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| ArrowReadError::WrongType {
            path: path.to_path_buf(),
            column: name.to_string(),
            found: array.data_type().to_string(),
        })
}

/// A coordinate, with anything within [`SNAP_MM`] of zero read as exactly zero.
pub fn snap(x: f64) -> f64 {
    if x.abs() <= SNAP_MM { 0.0 } else { x }
}

fn arrow_error(path: &Path, error: arrow::error::ArrowError) -> ArrowReadError {
    ArrowReadError::Arrow {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}
