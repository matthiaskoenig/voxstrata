/// The errors of the geometry crate. Every message names the offending file, column, unit or
/// source id, so a failed import says what to fix in which input.
#[derive(Debug, thiserror::Error)]
pub enum GeometryError {
    /// A unit string the table does not hold. The table is closed: a unit it does not know is
    /// refused, never guessed.
    #[error("unknown unit '{0}'")]
    UnknownUnit(String),

    /// A geometry store is never written over files: the directory exists and holds something.
    #[error("cannot write the geometry store: '{}' exists and is not empty", .0.display())]
    NotEmpty(std::path::PathBuf),
    /// A geometry that cannot be stored or a store that is not a geometry/1 store: the message
    /// names the graph, point set, array or attribute at fault.
    #[error("invalid geometry: {0}")]
    Invalid(String),
    /// An input the importer cannot read: a vessel set, its build record or a file of it, or a
    /// transform of another shape than the model's dimension takes. The message names the file,
    /// the key or the shape at fault.
    #[error("{0}")]
    Input(String),
    /// A source of the model that cannot be imported as it is, by its id.
    #[error("source '{id}': {message}")]
    Source {
        /// The id of the source in the model.
        id: String,
        /// What is wrong with it.
        message: String,
    },
    /// A failure of the store (files, Zarr metadata, codecs) at a path of it.
    #[error("geometry store '{path}': {message}")]
    Store {
        /// The directory of the store, or the array or group in it.
        path: String,
        /// What failed.
        message: String,
    },
    /// A file whose bytes are not the ones its build record states: the file was changed or
    /// replaced after the build.
    #[error(
        "'{file}' does not match its build record: recorded {recorded_bytes} bytes, sha256 \
         {recorded_sha256}; found {found_bytes} bytes, sha256 {found_sha256}"
    )]
    Mismatch {
        /// The file, as its path in the set.
        file: String,
        /// The size the record states.
        recorded_bytes: u64,
        /// The hash the record states.
        recorded_sha256: String,
        /// The size of the file.
        found_bytes: u64,
        /// The hash of the file.
        found_sha256: String,
    },
    /// An Arrow file the importer reads could not be read; the message names the file and the
    /// column.
    #[error(transparent)]
    Arrow(#[from] crate::arrow::ArrowReadError),
}
