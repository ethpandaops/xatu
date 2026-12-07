use std::{collections::HashMap, fs::File, path::PathBuf};

use anyhow::{Context, Result, bail};
use arrow::{
    array::{
        Array, ArrayRef, AsArray, BooleanArray, LargeStringArray, RecordBatch, StringArray, StringViewArray,
        UInt64Array,
    },
    compute::cast,
    datatypes::{DataType, UInt64Type},
};
use parquet::arrow::{ProjectionMask, arrow_reader::ParquetRecordBatchReaderBuilder};

use crate::util::strv;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Str,
    Int,
    Bool,
}

use Kind::{Bool, Int, Str};

enum Col {
    Str(StringArray),
    LargeStr(LargeStringArray),
    StrView(StringViewArray),
    Int(UInt64Array),
    Bool(BooleanArray),
    Missing,
}

struct Batch {
    len: usize,
    cols: HashMap<&'static str, Col>,
}

pub(crate) struct Rows {
    batches: Vec<Batch>,
}

impl Rows {
    pub(super) fn iter(&self) -> impl Iterator<Item = Row<'_>> {
        self.batches
            .iter()
            .flat_map(|batch| (0..batch.len).map(move |i| Row { batch, i }))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    batch: &'a Batch,
    i: usize,
}

impl<'a> Row<'a> {
    fn col(&self, name: &str) -> &'a Col {
        self.batch.cols.get(name).unwrap_or(&Col::Missing)
    }

    pub(super) fn str_ref(&self, name: &str) -> &'a str {
        match self.col(name) {
            Col::Str(a) if a.is_valid(self.i) => a.value(self.i),
            Col::LargeStr(a) if a.is_valid(self.i) => a.value(self.i),
            Col::StrView(a) if a.is_valid(self.i) => a.value(self.i),
            _ => "",
        }
    }

    pub(super) fn s(&self, name: &str) -> String {
        self.str_ref(name).to_string()
    }

    pub(super) fn opt_s(&self, name: &str) -> Option<xatu_proto::pbjson_types::StringValue> {
        match self.str_ref(name) {
            "" => None,
            s => strv(s.to_string()),
        }
    }

    pub(super) fn opt_u(&self, name: &str) -> Option<u64> {
        match self.col(name) {
            Col::Int(a) if a.is_valid(self.i) => Some(a.value(self.i)),
            _ => None,
        }
    }

    pub(super) fn u(&self, name: &str) -> u64 {
        self.opt_u(name).unwrap_or(0)
    }

    pub(super) fn u32(&self, name: &str) -> u32 {
        self.u(name) as u32
    }

    pub(super) fn b(&self, name: &str) -> bool {
        match self.col(name) {
            Col::Bool(a) => a.is_valid(self.i) && a.value(self.i),
            _ => false,
        }
    }
}

pub(super) fn read(files: &[PathBuf], fields: &'static [(&'static str, Kind)]) -> Result<Rows> {
    let mut batches = Vec::new();
    for file in files {
        batches.extend(
            read_file(file, fields).with_context(|| format!("failed to read parquet {}", file.display()))?,
        );
    }
    Ok(Rows { batches })
}

fn read_file(path: &PathBuf, fields: &'static [(&'static str, Kind)]) -> Result<Vec<Batch>> {
    let builder = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?;
    let schema = builder.schema().clone();
    let roots: Vec<usize> = fields
        .iter()
        .filter_map(|(name, _)| schema.index_of(name).ok())
        .collect();
    let mask = ProjectionMask::roots(builder.parquet_schema(), roots);
    let reader = builder.with_projection(mask).build()?;
    let mut out = Vec::new();
    for batch in reader {
        out.push(convert(&batch?, fields)?);
    }
    Ok(out)
}

fn convert(batch: &RecordBatch, fields: &'static [(&'static str, Kind)]) -> Result<Batch> {
    let mut cols = HashMap::with_capacity(fields.len());
    for (name, kind) in fields {
        let Some(array) = batch.column_by_name(name) else {
            cols.insert(*name, Col::Missing);
            continue;
        };
        cols.insert(*name, column(name, array, *kind)?);
    }
    Ok(Batch {
        len: batch.num_rows(),
        cols,
    })
}

fn column(name: &str, array: &ArrayRef, kind: Kind) -> Result<Col> {
    let dt = array.data_type();
    let col = match kind {
        Str if *dt == DataType::Utf8 => Col::Str(array.as_string::<i32>().clone()),
        Str if *dt == DataType::LargeUtf8 => Col::LargeStr(array.as_string::<i64>().clone()),
        Str if *dt == DataType::Utf8View => Col::StrView(array.as_string_view().clone()),
        Int if dt.is_integer() => Col::Int(
            cast(array, &DataType::UInt64)?
                .as_primitive::<UInt64Type>()
                .clone(),
        ),
        Bool if *dt == DataType::Boolean => Col::Bool(array.as_boolean().clone()),
        _ => bail!("column {name} has unexpected type {dt}"),
    };
    Ok(col)
}
