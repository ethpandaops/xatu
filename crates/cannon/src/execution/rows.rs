use std::collections::HashMap;

use anyhow::{Result, bail};
use cryo_freeze::polars::prelude::{DataType, Series};

use crate::util::strv;

use super::cryo::Frame;

/// The type a dataset expects one of cryo's columns to hold. `Str` covers cryo's hex-encoded
/// binary columns, `Int` any of its integer widths, and `U256` a value cryo renders as a decimal
/// string in a column named after it with `_string` appended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Str,
    Int,
    Bool,
    U256,
}

use Kind::{Bool, Int, Str, U256};

/// The name of the frame column a field is read from. cryo renders a u256 as a decimal string in
/// `<column>_string` when it is asked for one, and the dataset names the column cryo was asked
/// for, so the two are the same name everywhere else.
pub(super) fn frame_column(name: &str, kind: Kind) -> String {
    match kind {
        U256 => format!("{name}_string"),
        _ => name.to_string(),
    }
}

/// One of a collection's columns. Strings borrow from the collection they were read out of;
/// cryo renders the binary and u256 columns the datasets want as text.
pub(super) enum Col<'a> {
    Str(Vec<Option<&'a str>>),
    Int(Vec<Option<u64>>),
    Bool(Vec<Option<bool>>),
    Missing,
}

/// The rows of one collection, as the columns a dataset asked for.
pub(crate) struct Rows<'a> {
    len: usize,
    cols: HashMap<&'static str, Col<'a>>,
}

impl<'a> Rows<'a> {
    pub(super) fn new(len: usize, cols: HashMap<&'static str, Col<'a>>) -> Self {
        Self { len, cols }
    }

    pub(super) fn iter(&'a self) -> impl Iterator<Item = Row<'a>> {
        (0..self.len).map(move |i| Row { rows: self, i })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    rows: &'a Rows<'a>,
    i: usize,
}

impl<'a> Row<'a> {
    fn col(&self, name: &str) -> &'a Col<'a> {
        self.rows.cols.get(name).unwrap_or(&Col::Missing)
    }

    pub(super) fn str_ref(&self, name: &str) -> &'a str {
        match self.col(name) {
            Col::Str(values) => values.get(self.i).copied().flatten().unwrap_or_default(),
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
            Col::Int(values) => values.get(self.i).copied().flatten(),
            _ => None,
        }
    }

    pub(super) fn u(&self, name: &str) -> u64 {
        self.opt_u(name).unwrap_or(0)
    }

    pub(super) fn u32(&self, name: &str) -> u32 {
        self.u(name) as u32
    }

    pub(super) fn opt_b(&self, name: &str) -> Option<bool> {
        match self.col(name) {
            Col::Bool(values) => values.get(self.i).copied().flatten(),
            _ => None,
        }
    }

    pub(super) fn b(&self, name: &str) -> bool {
        match self.col(name) {
            Col::Bool(values) => values.get(self.i).copied().flatten().unwrap_or(false),
            _ => false,
        }
    }
}

pub(super) fn read<'a>(frame: &'a Frame, fields: &'static [(&'static str, Kind)]) -> Result<Rows<'a>> {
    let frame = frame.dataframe();
    let mut cols = HashMap::with_capacity(fields.len());
    for (name, kind) in fields {
        let column = frame_column(name, *kind);
        let col = match frame.column(&column) {
            Ok(values) => column_values(&column, values.as_materialized_series(), *kind)?,
            Err(_) => Col::Missing,
        };
        cols.insert(*name, col);
    }
    Ok(Rows::new(frame.height(), cols))
}

fn column_values<'a>(name: &str, series: &'a Series, kind: Kind) -> Result<Col<'a>> {
    let dtype = series.dtype();
    let col = match kind {
        Str | U256 if dtype == &DataType::String => Col::Str(series.str()?.iter().collect()),
        Int if dtype.is_integer() => Col::Int(series.cast(&DataType::UInt64)?.u64()?.iter().collect()),
        Bool if dtype == &DataType::Boolean => Col::Bool(series.bool()?.iter().collect()),
        _ => bail!("column {name} has unexpected type {dtype}"),
    };
    Ok(col)
}

#[cfg(test)]
pub(crate) mod tests {
    use cryo_freeze::polars::prelude::{Column, DataFrame, NamedFrom};

    use super::*;
    use crate::execution::datasets::{ALL, Dataset};

    pub(crate) fn frame(columns: Vec<Series>) -> Frame {
        let height = columns.first().map_or(0, |series| series.len());
        let columns = columns.into_iter().map(Column::from).collect();
        Frame::new(DataFrame::new(height, columns).unwrap())
    }

    fn dataset(cryo_name: &str) -> &'static Dataset {
        ALL.iter().find(|d| d.cryo_name == cryo_name).unwrap()
    }

    #[test]
    fn reads_the_columns_a_dataset_asked_for() {
        let frame = frame(vec![
            Series::new("block_number".into(), [7u32, 8]),
            Series::new("block_hash".into(), ["0xaa", "0xbb"]),
            Series::new("chain_id".into(), [1u64, 1]),
        ]);

        let rows = dataset("blocks").read(&frame).unwrap();

        let payloads = dataset("blocks").payloads(&rows, 100);
        let [xatu_proto::xatu::decorated_event::Data::ExecutionCanonicalBlock(blocks)] = payloads.as_slice()
        else {
            unreachable!("blocks payload");
        };
        let numbers: Vec<u64> = blocks.blocks.iter().map(|b| b.block_number).collect();
        assert_eq!(numbers, vec![7, 8]);
        assert_eq!(blocks.blocks[0].block_hash, "0xaa");
        assert!(blocks.blocks[0].parent_hash.is_none());
    }

    #[test]
    fn rejects_columns_of_the_wrong_type() {
        let frame = frame(vec![Series::new("block_number".into(), ["1", "2"])]);

        let err = dataset("blocks").read(&frame).err().unwrap();

        assert_eq!(err.to_string(), "column block_number has unexpected type str");
    }
}
