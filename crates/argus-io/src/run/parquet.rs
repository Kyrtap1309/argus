//! `objects.parquet` and `passes.parquet`, written with typed column
//! writers and read by row iteration.

use std::collections::BTreeMap;
use std::fs::File;
use std::ops::Range;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;

use ::parquet::basic::Compression;
use ::parquet::data_type::{BoolType, ByteArray, ByteArrayType, DoubleType, Int64Type};
use ::parquet::errors::ParquetError;
use ::parquet::file::properties::{EnabledStatistics, WriterProperties};
use ::parquet::file::reader::{FileReader, SerializedFileReader};
use ::parquet::file::writer::SerializedFileWriter;
use ::parquet::record::{Field, Row};
use ::parquet::schema::parser::parse_message_type;
use ::parquet::schema::types::{ColumnPath, Type};
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{ObjectRecord, Rejection, SensorRecord};
use argus_core::units::{Deg, Km};

use super::{RunFileError, tai_ns};
use crate::time::from_file_time as epoch;

/// Rows per row group.
const ROW_GROUP_ROWS: usize = 1_000_000;

const OBJECTS_SCHEMA: &str = "
message objects {
  required int64 norad (INTEGER(64, false));
  optional binary name (STRING);
  required binary class (STRING);
  optional binary rejected_reason (STRING);
}
";

const PASSES_SCHEMA: &str = "
message passes {
  required int64 norad (INTEGER(64, false));
  required binary sensor_id (STRING);
  required int64 start_tai_ns;
  required int64 end_tai_ns;
  required double max_elevation_deg;
  required int64 t_max_elevation_tai_ns;
  required double min_range_km;
  required boolean start_truncated;
  required boolean end_truncated;
}
";

/// The values of one column for one row group.
enum Column {
    /// `uint64`, stored in the `int64` physical type.
    U64(Vec<u64>),
    I64(Vec<i64>),
    F64(Vec<f64>),
    Bool(Vec<bool>),
    Str(Vec<ByteArray>),
    /// A nullable string.
    OptStr(Vec<Option<ByteArray>>),
}

fn parquet_error(path: &Path) -> impl Fn(ParquetError) -> RunFileError + '_ {
    |source| RunFileError::Parquet {
        path: path.to_path_buf(),
        source,
    }
}

fn invalid(path: &Path, message: String) -> RunFileError {
    RunFileError::Invalid {
        path: path.to_path_buf(),
        message,
    }
}

/// A schema of this module; the constants are valid.
fn schema(message: &str, path: &Path) -> Result<Type, RunFileError> {
    parse_message_type(message).map_err(parquet_error(path))
}

/// Snappy, statistics on, dictionary encoding only for `dictionary`, no
/// key-value metadata, the crate's default `created_by`.
fn properties(dictionary: &[&str]) -> WriterProperties {
    dictionary
        .iter()
        .fold(
            WriterProperties::builder()
                .set_compression(Compression::SNAPPY)
                .set_statistics_enabled(EnabledStatistics::Page)
                .set_dictionary_enabled(false)
                .set_max_row_group_row_count(Some(ROW_GROUP_ROWS)),
            |builder, column| {
                builder.set_column_dictionary_enabled(ColumnPath::from(*column), true)
            },
        )
        .build()
}

/// A Parquet file of `rows` rows in `schema`, one row group per
/// [`ROW_GROUP_ROWS`]; `columns` gives the columns of a range of rows.
fn write_table(
    path: &Path,
    schema: Type,
    properties: WriterProperties,
    rows: usize,
    columns: impl Fn(Range<usize>) -> Result<Vec<Column>, RunFileError>,
) -> Result<Vec<u8>, RunFileError> {
    let error = parquet_error(path);
    let mut bytes = Vec::new();
    let mut writer = SerializedFileWriter::new(&mut bytes, Arc::new(schema), Arc::new(properties))
        .map_err(&error)?;
    let mut start = 0;
    while start < rows {
        let end = rows.min(start + ROW_GROUP_ROWS);
        let mut group = writer.next_row_group().map_err(&error)?;
        for column in columns(start..end)? {
            let mut writer = group
                .next_column()
                .map_err(&error)?
                .ok_or_else(|| invalid(path, "more columns than the schema has".to_owned()))?;
            match column {
                Column::U64(values) => {
                    // Parquet stores `uint64` in the bits of an `int64`.
                    let values: Vec<i64> = values.into_iter().map(u64::cast_signed).collect();
                    writer.typed::<Int64Type>().write_batch(&values, None, None)
                }
                Column::I64(values) => writer.typed::<Int64Type>().write_batch(&values, None, None),
                Column::F64(values) => writer
                    .typed::<DoubleType>()
                    .write_batch(&values, None, None),
                Column::Bool(values) => writer.typed::<BoolType>().write_batch(&values, None, None),
                Column::Str(values) => writer
                    .typed::<ByteArrayType>()
                    .write_batch(&values, None, None),
                Column::OptStr(values) => {
                    let levels: Vec<i16> = values.iter().map(|v| i16::from(v.is_some())).collect();
                    let present: Vec<ByteArray> = values.into_iter().flatten().collect();
                    writer
                        .typed::<ByteArrayType>()
                        .write_batch(&present, Some(&levels), None)
                }
            }
            .map_err(&error)?;
            writer.close().map_err(&error)?;
        }
        group.close().map_err(&error)?;
        start = end;
    }
    writer.close().map_err(&error)?;
    Ok(bytes)
}

fn str(s: &str) -> ByteArray {
    ByteArray::from(s.as_bytes().to_vec())
}

/// The bytes of `objects.parquet` (written to `path`).
pub(super) fn objects(path: &Path, objects: &[ObjectRecord]) -> Result<Vec<u8>, RunFileError> {
    write_table(
        path,
        schema(OBJECTS_SCHEMA, path)?,
        properties(&[]),
        objects.len(),
        |rows| {
            let objects = &objects[rows];
            Ok(vec![
                Column::U64(objects.iter().map(|o| o.norad.0).collect()),
                Column::OptStr(objects.iter().map(|o| o.name.as_deref().map(str)).collect()),
                Column::Str(objects.iter().map(|o| str(o.class.code())).collect()),
                Column::OptStr(
                    objects
                        .iter()
                        .map(|o| o.rejected.as_ref().map(|r| str(&r.to_string())))
                        .collect(),
                ),
            ])
        },
    )
}

/// The bytes of `passes.parquet` (written to `path`); a pass's sensor is
/// written as its id in `sensors`.
pub(super) fn passes(
    path: &Path,
    passes: &[Pass],
    sensors: &[SensorRecord],
) -> Result<Vec<u8>, RunFileError> {
    let times = |passes: &[Pass], time: fn(&Pass) -> argus_core::Epoch| {
        passes
            .iter()
            .map(|p| tai_ns(time(p)))
            .collect::<Result<Vec<_>, _>>()
    };
    write_table(
        path,
        schema(PASSES_SCHEMA, path)?,
        properties(&["sensor_id"]),
        passes.len(),
        |rows| {
            let passes = &passes[rows];
            let sensor_ids = passes
                .iter()
                .map(|p| {
                    sensors
                        .get(usize::from(p.sensor.0))
                        .map(|s| str(&s.id.0))
                        .ok_or(RunFileError::SensorIndex {
                            norad: p.norad,
                            index: p.sensor.0,
                            count: sensors.len(),
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(vec![
                Column::U64(passes.iter().map(|p| p.norad.0).collect()),
                Column::Str(sensor_ids),
                Column::I64(times(passes, |p| p.start)?),
                Column::I64(times(passes, |p| p.end)?),
                Column::F64(passes.iter().map(|p| p.max_elevation.0).collect()),
                Column::I64(times(passes, |p| p.t_max_elevation)?),
                Column::F64(passes.iter().map(|p| p.min_range.0).collect()),
                Column::Bool(passes.iter().map(|p| p.start_truncated).collect()),
                Column::Bool(passes.iter().map(|p| p.end_truncated).collect()),
            ])
        },
    )
}

/// Reads the Parquet file at `path`, which must have the schema `message`,
/// converting each row with `convert` as it is read.
fn read_rows<T>(
    path: &Path,
    message: &str,
    mut convert: impl FnMut(&Fields<'_>) -> Result<T, RunFileError>,
) -> Result<Vec<T>, RunFileError> {
    let error = parquet_error(path);
    let file = File::open(path).map_err(|source| RunFileError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let reader = SerializedFileReader::new(file).map_err(&error)?;
    let expected = schema(message, path)?;
    let actual = reader.metadata().file_metadata().schema();
    if *actual != expected {
        return Err(invalid(
            path,
            format!("unexpected schema {actual:?}, expected {expected:?}"),
        ));
    }
    reader
        .get_row_iter(None)
        .map_err(&error)?
        .map(|row| convert(&Fields::new(path, &row.map_err(&error)?)))
        .collect()
}

/// One row's fields, checked by type.
struct Fields<'a> {
    path: &'a Path,
    fields: Vec<&'a Field>,
}

impl<'a> Fields<'a> {
    fn new(path: &'a Path, row: &'a Row) -> Self {
        Self {
            path,
            fields: row.get_column_iter().map(|(_, field)| field).collect(),
        }
    }

    fn field(&self, i: usize) -> Option<&'a Field> {
        self.fields.get(i).copied()
    }

    fn wrong(&self, i: usize, expected: &str) -> RunFileError {
        invalid(
            self.path,
            format!("column {i} is {:?}, expected {expected}", self.field(i)),
        )
    }

    fn u64(&self, i: usize) -> Result<u64, RunFileError> {
        match self.field(i) {
            Some(Field::ULong(v)) => Ok(*v),
            _ => Err(self.wrong(i, "a uint64")),
        }
    }

    fn i64(&self, i: usize) -> Result<i64, RunFileError> {
        match self.field(i) {
            Some(Field::Long(v)) => Ok(*v),
            _ => Err(self.wrong(i, "an int64")),
        }
    }

    fn f64(&self, i: usize) -> Result<f64, RunFileError> {
        match self.field(i) {
            Some(Field::Double(v)) => Ok(*v),
            _ => Err(self.wrong(i, "a double")),
        }
    }

    fn bool(&self, i: usize) -> Result<bool, RunFileError> {
        match self.field(i) {
            Some(Field::Bool(v)) => Ok(*v),
            _ => Err(self.wrong(i, "a boolean")),
        }
    }

    fn str(&self, i: usize) -> Result<&'a str, RunFileError> {
        match self.field(i) {
            Some(Field::Str(v)) => Ok(v),
            _ => Err(self.wrong(i, "a string")),
        }
    }

    fn opt_str(&self, i: usize) -> Result<Option<&'a str>, RunFileError> {
        match self.field(i) {
            Some(Field::Null) => Ok(None),
            Some(Field::Str(v)) => Ok(Some(v)),
            _ => Err(self.wrong(i, "a string or null")),
        }
    }
}

/// Reads `objects.parquet` at `path`.
pub(super) fn read_objects(path: &Path) -> Result<Vec<ObjectRecord>, RunFileError> {
    read_rows(path, OBJECTS_SCHEMA, |f| {
        let class = f.str(2)?;
        Ok(ObjectRecord {
            norad: NoradId(f.u64(0)?),
            name: f.opt_str(1)?.map(str::to_owned),
            class: OrbitClass::from_str(class).map_err(|err| invalid(path, err.to_string()))?,
            rejected: f.opt_str(3)?.map(Rejection::from_text),
        })
    })
}

/// Reads `passes.parquet` at `path`, mapping sensor ids to positions in
/// `sensors`.
pub(super) fn read_passes(
    path: &Path,
    sensors: &[SensorRecord],
) -> Result<Vec<Pass>, RunFileError> {
    let mut index = BTreeMap::new();
    for (i, sensor) in sensors.iter().enumerate() {
        let i = u16::try_from(i).map_err(|_| {
            invalid(
                path,
                format!("{} sensors do not fit a sensor index", sensors.len()),
            )
        })?;
        index.insert(sensor.id.0.as_str(), SensorIndex(i));
    }
    read_rows(path, PASSES_SCHEMA, |f| {
        let id = f.str(1)?;
        let sensor = *index.get(id).ok_or_else(|| RunFileError::UnknownSensor {
            path: path.to_path_buf(),
            id: id.to_owned(),
        })?;
        Ok(Pass {
            norad: NoradId(f.u64(0)?),
            sensor,
            start: epoch(f.i64(2)?),
            end: epoch(f.i64(3)?),
            max_elevation: Deg(f.f64(4)?),
            t_max_elevation: epoch(f.i64(5)?),
            min_range: Km(f.f64(6)?),
            start_truncated: f.bool(7)?,
            end_truncated: f.bool(8)?,
        })
    })
}

#[cfg(test)]
mod tests {
    use ::parquet::basic::Encoding;
    use ::parquet::file::reader::SerializedFileReader;
    use argus_core::Epoch;
    use argus_core::scenario::SensorKind;
    use argus_core::sensor::SensorId;

    use super::*;

    #[test]
    fn pass_table_uses_the_fixed_writer_properties() {
        let start = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
        let pass = Pass {
            norad: NoradId(25544),
            sensor: SensorIndex(0),
            start,
            end: start + 60.0,
            max_elevation: Deg(45.0),
            t_max_elevation: start + 30.0,
            min_range: Km(800.0),
            start_truncated: false,
            end_truncated: true,
        };
        let sensors = [SensorRecord {
            id: SensorId("alpha".to_owned()),
            kind: SensorKind::Radar,
            latitude: Deg(0.0),
            longitude: Deg(0.0),
            altitude: Km(0.0),
        }];
        let path = Path::new("passes.parquet");
        let bytes = passes(path, &[pass, pass], &sensors).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("passes.parquet");
        std::fs::write(&file, bytes).unwrap();
        let reader = SerializedFileReader::new(File::open(&file).unwrap()).unwrap();
        let metadata = reader.metadata();
        assert!(metadata.file_metadata().key_value_metadata().is_none());
        assert_eq!(metadata.num_row_groups(), 1);
        let group = metadata.row_group(0);
        for column in group.columns() {
            assert_eq!(column.compression(), Compression::SNAPPY);
            assert!(column.statistics().is_some(), "{}", column.column_path());
            let dictionary = column.dictionary_page_offset().is_some();
            assert_eq!(
                dictionary,
                column.column_path().string() == "sensor_id",
                "{}",
                column.column_path()
            );
        }
        assert!(
            group
                .column(1)
                .encodings()
                .any(|e| e == Encoding::RLE_DICTIONARY)
        );
    }
}
