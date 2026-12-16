use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr};

use clickhouse::native::DataTypeNode;
use clickhouse::native::builder::BlockBuilder;
use clickhouse::native::encode::{Encode, ValueWriter};
use clickhouse_types::data_types::{DateTimePrecision, DecimalType};
use ruint::aliases::U256;
use xatu_proto::Timestamp;

type BoxedError = Box<dyn std::error::Error + Send + Sync>;

/// Column data in `ClickHouse`'s Native layout, sent over the native protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeData {
    Fixed {
        width: usize,
        rows: usize,
        data: Vec<u8>,
    },
    Strings {
        ends: Vec<u64>,
        data: Vec<u8>,
    },
    Nullable {
        nulls: Vec<u8>,
        inner: Box<NativeData>,
    },
    Array {
        ends: Vec<u64>,
        inner: Box<NativeData>,
    },
    Tuple(Vec<NativeData>),
}

impl NativeData {
    fn fixed<const W: usize>(values: impl ExactSizeIterator<Item = [u8; W]>) -> Self {
        let rows = values.len();
        Self::Fixed {
            width: W,
            rows,
            data: values.flatten().collect(),
        }
    }

    fn array<T>(rows: &[&[T]], inner: impl FnOnce(&[&T]) -> Self) -> Self {
        let mut ends = Vec::with_capacity(rows.len());
        let mut items = Vec::new();
        for row in rows {
            items.extend(row.iter());
            ends.push(items.len() as u64);
        }
        Self::Array {
            ends,
            inner: Box::new(inner(&items)),
        }
    }
}

/// A named column of a [`NativeBlock`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeColumn {
    pub name: String,
    pub data_type: String,
    pub data: NativeData,
}

/// A batch's columns in `ClickHouse`'s Native layout, for the native protocol.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeBlock {
    pub columns: Vec<NativeColumn>,
}

/// Receives a batch's columns: the `clickhouse` crate's [`BlockBuilder`] for the
/// HTTP interface or a [`NativeBlock`] for the native protocol.
pub trait Sink {
    fn column<C: Column>(&mut self, name: &str, column: &C) -> anyhow::Result<()>;
}

impl Sink for BlockBuilder {
    fn column<C: Column>(&mut self, name: &str, column: &C) -> anyhow::Result<()> {
        self.upsert_column::<C::Item<'_>>(name)?
            .add_all((0..column.len()).map(|i| column.item(i)))
            .map_err(|e| anyhow::anyhow!("encoding column {name}: {e}"))?;
        Ok(())
    }
}

impl Sink for NativeBlock {
    fn column<C: Column>(&mut self, name: &str, column: &C) -> anyhow::Result<()> {
        self.columns.push(NativeColumn {
            name: name.to_string(),
            data_type: <C::Item<'_> as Encode>::produces().to_string(),
            data: column.native(),
        });
        Ok(())
    }
}

/// Values stored in the elements of `Array` and `Map` columns.
pub trait NativeElem: Sized {
    fn native(items: &[&Self]) -> NativeData;
}

macro_rules! native_elem {
    ($($ty:ty),*) => {
        $(
            impl NativeElem for $ty {
                fn native(items: &[&Self]) -> NativeData {
                    NativeData::fixed(items.iter().map(|v| v.to_le_bytes()))
                }
            }
        )*
    };
}

native_elem!(u8, u16, u32, u64, i32, i64, f64);

impl<T: NativeElem + Default> NativeElem for Option<T> {
    fn native(items: &[&Self]) -> NativeData {
        let fallback = T::default();
        let values: Vec<&T> = items.iter().map(|v| v.as_ref().unwrap_or(&fallback)).collect();
        NativeData::Nullable {
            nulls: items.iter().map(|v| u8::from(v.is_none())).collect(),
            inner: Box::new(T::native(&values)),
        }
    }
}

impl NativeElem for String {
    fn native(items: &[&Self]) -> NativeData {
        let mut ends = Vec::with_capacity(items.len());
        let mut data = Vec::new();
        for s in items {
            data.extend_from_slice(s.as_bytes());
            ends.push(data.len() as u64);
        }
        NativeData::Strings { ends, data }
    }
}

impl<T: NativeElem> NativeElem for Vec<T> {
    fn native(items: &[&Self]) -> NativeData {
        let rows: Vec<&[T]> = items.iter().map(|v| v.as_slice()).collect();
        NativeData::array(&rows, T::native)
    }
}

pub trait Column: Default + Send {
    type Item<'a>: Encode
    where
        Self: 'a;

    fn len(&self) -> usize;
    fn item(&self, i: usize) -> Self::Item<'_>;
    fn push_default(&mut self);
    fn native(&self) -> NativeData;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn encode_into<S: Sink>(&self, block: &mut S, name: &str) -> anyhow::Result<()> {
        block.column(name, self)
    }
}

pub trait Push<V> {
    fn push(&mut self, value: V);
}

#[derive(Debug, Clone)]
pub struct Col<T>(pub Vec<T>);

impl<T> Default for Col<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

macro_rules! scalar_column {
    ($($ty:ty),*) => {
        $(
            impl Column for Col<$ty> {
                type Item<'a> = $ty;

                fn len(&self) -> usize {
                    self.0.len()
                }

                fn item(&self, i: usize) -> $ty {
                    self.0[i]
                }

                fn push_default(&mut self) {
                    self.0.push(<$ty>::default());
                }

                fn native(&self) -> NativeData {
                    NativeData::fixed(self.0.iter().map(|v| v.to_le_bytes()))
                }
            }

            impl Push<$ty> for Col<$ty> {
                fn push(&mut self, value: $ty) {
                    self.0.push(value);
                }
            }
        )*
    };
}

scalar_column!(u8, u16, u32, u64, u128, i8, i16, i32, i64, f32, f64);

impl Column for Col<bool> {
    type Item<'a> = bool;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> bool {
        self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(false);
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| [u8::from(*v)]))
    }
}

impl Push<bool> for Col<bool> {
    fn push(&mut self, value: bool) {
        self.0.push(value);
    }
}

impl Column for Col<Ipv6Addr> {
    type Item<'a> = Ipv6Addr;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> Ipv6Addr {
        self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(Ipv6Addr::UNSPECIFIED);
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(Ipv6Addr::octets))
    }
}

impl Push<Ipv6Addr> for Col<Ipv6Addr> {
    fn push(&mut self, value: Ipv6Addr) {
        self.0.push(value);
    }
}

impl Column for Col<Ipv4Addr> {
    type Item<'a> = Ipv4Addr;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> Ipv4Addr {
        self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(Ipv4Addr::UNSPECIFIED);
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| v.to_bits().to_le_bytes()))
    }
}

impl Push<Ipv4Addr> for Col<Ipv4Addr> {
    fn push(&mut self, value: Ipv4Addr) {
        self.0.push(value);
    }
}

impl Column for Col<uuid::Uuid> {
    type Item<'a> = uuid::Uuid;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> uuid::Uuid {
        self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(uuid::Uuid::nil());
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| {
            let (hi, lo) = v.as_u64_pair();
            let mut bytes = [0u8; 16];
            bytes[..8].copy_from_slice(&hi.to_le_bytes());
            bytes[8..].copy_from_slice(&lo.to_le_bytes());
            bytes
        }))
    }
}

impl Push<uuid::Uuid> for Col<uuid::Uuid> {
    fn push(&mut self, value: uuid::Uuid) {
        self.0.push(value);
    }
}

pub struct StrRef<'a>(pub &'a [u8]);

impl Encode for StrRef<'_> {
    fn produces() -> DataTypeNode {
        DataTypeNode::String
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_string(self.0)?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct StrCol {
    data: Vec<u8>,
    ends: Vec<usize>,
}

impl StrCol {
    pub fn push_bytes(&mut self, value: &[u8]) {
        self.data.extend_from_slice(value);
        self.ends.push(self.data.len());
    }

    pub fn get(&self, i: usize) -> &[u8] {
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.data[start..self.ends[i]]
    }
}

impl Column for StrCol {
    type Item<'a> = StrRef<'a>;

    fn len(&self) -> usize {
        self.ends.len()
    }

    fn item(&self, i: usize) -> StrRef<'_> {
        StrRef(self.get(i))
    }

    fn push_default(&mut self) {
        self.ends.push(self.data.len());
    }

    fn native(&self) -> NativeData {
        NativeData::Strings {
            ends: self.ends.iter().map(|e| *e as u64).collect(),
            data: self.data.clone(),
        }
    }
}

impl Push<&[u8]> for StrCol {
    fn push(&mut self, value: &[u8]) {
        self.push_bytes(value);
    }
}

impl Push<&str> for StrCol {
    fn push(&mut self, value: &str) {
        self.push_bytes(value.as_bytes());
    }
}

impl Push<&String> for StrCol {
    fn push(&mut self, value: &String) {
        self.push_bytes(value.as_bytes());
    }
}

impl Push<String> for StrCol {
    fn push(&mut self, value: String) {
        self.push_bytes(value.as_bytes());
    }
}

pub struct FixedRef<'a, const N: usize>(pub &'a [u8]);

impl<const N: usize> Encode for FixedRef<'_, N> {
    fn produces() -> DataTypeNode {
        DataTypeNode::FixedString(N)
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_fixed(self.0)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct FixedStr<const N: usize> {
    data: Vec<u8>,
}

impl<const N: usize> Default for FixedStr<N> {
    fn default() -> Self {
        Self { data: Vec::new() }
    }
}

impl<const N: usize> FixedStr<N> {
    pub fn push_bytes(&mut self, value: &[u8]) {
        let n = value.len().min(N);
        self.data.extend_from_slice(&value[..n]);
        self.data.resize(self.data.len() + (N - n), 0);
    }

    pub fn get(&self, i: usize) -> &[u8] {
        &self.data[i * N..(i + 1) * N]
    }
}

impl<const N: usize> Column for FixedStr<N> {
    type Item<'a> = FixedRef<'a, N>;

    fn len(&self) -> usize {
        self.data.len() / N
    }

    fn item(&self, i: usize) -> FixedRef<'_, N> {
        FixedRef(self.get(i))
    }

    fn push_default(&mut self) {
        self.data.resize(self.data.len() + N, 0);
    }

    fn native(&self) -> NativeData {
        NativeData::Fixed {
            width: N,
            rows: self.len(),
            data: self.data.clone(),
        }
    }
}

impl<const N: usize> Push<&str> for FixedStr<N> {
    fn push(&mut self, value: &str) {
        self.push_bytes(value.as_bytes());
    }
}

impl<const N: usize> Push<&String> for FixedStr<N> {
    fn push(&mut self, value: &String) {
        self.push_bytes(value.as_bytes());
    }
}

impl<const N: usize> Push<String> for FixedStr<N> {
    fn push(&mut self, value: String) {
        self.push_bytes(value.as_bytes());
    }
}

impl<const N: usize> Push<&[u8]> for FixedStr<N> {
    fn push(&mut self, value: &[u8]) {
        self.push_bytes(value);
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Dt(pub u32);

impl Encode for Dt {
    fn produces() -> DataTypeNode {
        DataTypeNode::DateTime(None)
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_fixed(&self.0.to_le_bytes())?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct DateTime(pub Vec<u32>);

impl Column for DateTime {
    type Item<'a> = Dt;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> Dt {
        Dt(self.0[i])
    }

    fn push_default(&mut self) {
        self.0.push(0);
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| v.to_le_bytes()))
    }
}

pub fn ts_unix(ts: &Timestamp) -> i64 {
    ts.seconds
}

fn saturating_u32(secs: i64) -> u32 {
    u32::try_from(secs.max(0)).unwrap_or(u32::MAX)
}

impl Push<i64> for DateTime {
    fn push(&mut self, secs: i64) {
        self.0.push(saturating_u32(secs));
    }
}

impl Push<Option<&Timestamp>> for DateTime {
    fn push(&mut self, ts: Option<&Timestamp>) {
        self.0.push(ts.map_or(0, |t| saturating_u32(ts_unix(t))));
    }
}

impl Push<&Option<Timestamp>> for DateTime {
    fn push(&mut self, ts: &Option<Timestamp>) {
        self.push(ts.as_ref());
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Dt64<const P: u8>(pub i64);

fn precision(p: u8) -> DateTimePrecision {
    match p {
        0 => DateTimePrecision::Precision0,
        1 => DateTimePrecision::Precision1,
        2 => DateTimePrecision::Precision2,
        4 => DateTimePrecision::Precision4,
        5 => DateTimePrecision::Precision5,
        6 => DateTimePrecision::Precision6,
        7 => DateTimePrecision::Precision7,
        8 => DateTimePrecision::Precision8,
        9 => DateTimePrecision::Precision9,
        _ => DateTimePrecision::Precision3,
    }
}

impl<const P: u8> Encode for Dt64<P> {
    fn produces() -> DataTypeNode {
        DataTypeNode::DateTime64(precision(P), None)
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_fixed(&self.0.to_le_bytes())?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct DateTime64<const P: u8>(pub Vec<i64>);

impl<const P: u8> Default for DateTime64<P> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<const P: u8> DateTime64<P> {
    fn ticks(ts: &Timestamp) -> i64 {
        let nanos = i128::from(ts.seconds) * 1_000_000_000 + i128::from(ts.nanos);
        let ticks = nanos / 10_i128.pow(9 - u32::from(P.min(9)));
        i64::try_from(ticks).unwrap_or(if ticks < 0 { i64::MIN } else { i64::MAX })
    }

    fn scale_from_nanos(nanos: i64) -> i64 {
        nanos / 10_i64.pow(9 - u32::from(P.min(9)))
    }
}

impl<const P: u8> Column for DateTime64<P> {
    type Item<'a> = Dt64<P>;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> Dt64<P> {
        Dt64(self.0[i])
    }

    fn push_default(&mut self) {
        self.0.push(0);
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| v.to_le_bytes()))
    }
}

impl<const P: u8> Push<Option<&Timestamp>> for DateTime64<P> {
    fn push(&mut self, ts: Option<&Timestamp>) {
        self.0.push(ts.map_or(0, Self::ticks));
    }
}

impl<const P: u8> Push<&Option<Timestamp>> for DateTime64<P> {
    fn push(&mut self, ts: &Option<Timestamp>) {
        self.push(ts.as_ref());
    }
}

/// Nanoseconds since the Unix epoch, as telemetry events carry their times.
/// Values beyond `i64::MAX` wrap, so routes reject them before appending.
#[derive(Debug, Clone, Copy)]
pub struct UnixNanos(pub u64);

impl<const P: u8> Push<UnixNanos> for DateTime64<P> {
    fn push(&mut self, ns: UnixNanos) {
        self.0.push(Self::scale_from_nanos(ns.0 as i64));
    }
}

#[derive(Debug, Clone, Copy)]
pub struct U256Le(pub [u8; 32]);

impl Encode for U256Le {
    fn produces() -> DataTypeNode {
        DataTypeNode::UInt256
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_fixed(&self.0)?;
        Ok(())
    }
}

impl NativeElem for U256Le {
    fn native(items: &[&Self]) -> NativeData {
        NativeData::fixed(items.iter().map(|v| v.0))
    }
}

impl From<U256> for U256Le {
    fn from(v: U256) -> Self {
        Self(v.to_le_bytes())
    }
}

#[derive(Debug, Default, Clone)]
pub struct UInt256(pub Vec<U256Le>);

impl Column for UInt256 {
    type Item<'a> = U256Le;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> U256Le {
        self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(U256Le([0; 32]));
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| v.0))
    }
}

impl Push<U256> for UInt256 {
    fn push(&mut self, value: U256) {
        self.0.push(value.into());
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Dec<const P: u8, const S: u8>(pub i64);

impl<const P: u8, const S: u8> Encode for Dec<P, S> {
    fn produces() -> DataTypeNode {
        DataTypeNode::Decimal(P, S, DecimalType::Decimal64)
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_fixed(&self.0.to_le_bytes())?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Decimal<const P: u8, const S: u8>(pub Vec<i64>);

impl<const P: u8, const S: u8> Default for Decimal<P, S> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<const P: u8, const S: u8> Column for Decimal<P, S> {
    type Item<'a> = Dec<P, S>;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> Dec<P, S> {
        Dec(self.0[i])
    }

    fn push_default(&mut self) {
        self.0.push(0);
    }

    fn native(&self) -> NativeData {
        NativeData::fixed(self.0.iter().map(|v| v.to_le_bytes()))
    }
}

impl<const P: u8, const S: u8> Push<i64> for Decimal<P, S> {
    fn push(&mut self, value: i64) {
        self.0.push(value);
    }
}

#[derive(Debug, Clone)]
pub struct Nullable<C> {
    inner: C,
    nulls: Vec<bool>,
}

impl<C: Default> Default for Nullable<C> {
    fn default() -> Self {
        Self {
            inner: C::default(),
            nulls: Vec::new(),
        }
    }
}

impl<C: Column> Nullable<C> {
    pub fn push_null(&mut self) {
        self.inner.push_default();
        self.nulls.push(true);
    }

    pub fn is_null(&self, i: usize) -> bool {
        self.nulls[i]
    }

    pub fn inner(&self) -> &C {
        &self.inner
    }
}

impl<C: Column> Column for Nullable<C> {
    type Item<'a>
        = Option<C::Item<'a>>
    where
        C: 'a;

    fn len(&self) -> usize {
        self.nulls.len()
    }

    fn item(&self, i: usize) -> Self::Item<'_> {
        if self.nulls[i] {
            None
        } else {
            Some(self.inner.item(i))
        }
    }

    fn push_default(&mut self) {
        self.push_null();
    }

    fn native(&self) -> NativeData {
        NativeData::Nullable {
            nulls: self.nulls.iter().map(|n| u8::from(*n)).collect(),
            inner: Box::new(self.inner.native()),
        }
    }
}

impl<C: Column + Push<V>, V> Push<Option<V>> for Nullable<C> {
    fn push(&mut self, value: Option<V>) {
        match value {
            Some(v) => {
                self.inner.push(v);
                self.nulls.push(false);
            }
            None => self.push_null(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FixedOwned<const N: usize>(pub Vec<u8>);

impl<const N: usize> FixedOwned<N> {
    pub fn new(value: &[u8]) -> Self {
        let mut v = value[..value.len().min(N)].to_vec();
        v.resize(N, 0);
        Self(v)
    }
}

impl<const N: usize> Encode for FixedOwned<N> {
    fn produces() -> DataTypeNode {
        DataTypeNode::FixedString(N)
    }

    fn encode(&self, writer: &mut ValueWriter<'_>) -> Result<(), BoxedError> {
        writer.write_fixed(&self.0)?;
        Ok(())
    }
}

impl<const N: usize> NativeElem for FixedOwned<N> {
    fn native(items: &[&Self]) -> NativeData {
        NativeData::Fixed {
            width: N,
            rows: items.len(),
            data: items.iter().flat_map(|v| v.0.iter().copied()).collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Arr<T>(pub Vec<Vec<T>>);

impl<T> Default for Arr<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Encode + NativeElem + Send> Column for Arr<T> {
    type Item<'a>
        = &'a Vec<T>
    where
        T: 'a;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> &Vec<T> {
        &self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(Vec::new());
    }

    fn native(&self) -> NativeData {
        let rows: Vec<&[T]> = self.0.iter().map(Vec::as_slice).collect();
        NativeData::array(&rows, T::native)
    }
}

impl<T> Push<Vec<T>> for Arr<T> {
    fn push(&mut self, value: Vec<T>) {
        self.0.push(value);
    }
}

impl<T: Clone> Push<&[T]> for Arr<T> {
    fn push(&mut self, value: &[T]) {
        self.0.push(value.to_vec());
    }
}

impl<T: Clone> Push<&Vec<T>> for Arr<T> {
    fn push(&mut self, value: &Vec<T>) {
        self.0.push(value.clone());
    }
}

impl<const N: usize> Push<&[String]> for Arr<FixedOwned<N>> {
    fn push(&mut self, value: &[String]) {
        self.0
            .push(value.iter().map(|s| FixedOwned::new(s.as_bytes())).collect());
    }
}

impl<const N: usize> Push<&Vec<String>> for Arr<FixedOwned<N>> {
    fn push(&mut self, value: &Vec<String>) {
        self.push(value.as_slice());
    }
}

impl<const N: usize> Push<Vec<String>> for Arr<FixedOwned<N>> {
    fn push(&mut self, value: Vec<String>) {
        self.push(value.as_slice());
    }
}

impl Push<Vec<U256>> for Arr<U256Le> {
    fn push(&mut self, value: Vec<U256>) {
        self.0.push(value.into_iter().map(U256Le::from).collect());
    }
}

#[derive(Debug, Clone)]
pub struct MapCol<K, V>(pub Vec<BTreeMap<K, V>>);

impl<K, V> Default for MapCol<K, V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: Encode + NativeElem + Ord + Send, V: Encode + NativeElem + Send> Column for MapCol<K, V> {
    type Item<'a>
        = &'a BTreeMap<K, V>
    where
        K: 'a,
        V: 'a;

    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, i: usize) -> &BTreeMap<K, V> {
        &self.0[i]
    }

    fn push_default(&mut self) {
        self.0.push(BTreeMap::new());
    }

    fn native(&self) -> NativeData {
        let mut ends = Vec::with_capacity(self.0.len());
        let mut keys = Vec::new();
        let mut values = Vec::new();
        for map in &self.0 {
            for (k, v) in map {
                keys.push(k);
                values.push(v);
            }
            ends.push(keys.len() as u64);
        }
        NativeData::Array {
            ends,
            inner: Box::new(NativeData::Tuple(vec![K::native(&keys), V::native(&values)])),
        }
    }
}

impl<K, V> Push<BTreeMap<K, V>> for MapCol<K, V> {
    fn push(&mut self, value: BTreeMap<K, V>) {
        self.0.push(value);
    }
}

impl Push<&std::collections::HashMap<String, String>> for MapCol<String, String> {
    fn push(&mut self, value: &std::collections::HashMap<String, String>) {
        self.0
            .push(value.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
}

impl Push<Option<&std::collections::HashMap<String, String>>> for MapCol<String, String> {
    fn push(&mut self, value: Option<&std::collections::HashMap<String, String>>) {
        match value {
            Some(map) => self.push(map),
            None => self.push_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_outside_the_column_range_saturate() {
        let year_2286 = Timestamp {
            seconds: 10_000_000_000,
            nanos: 0,
        };
        let before_1970 = Timestamp {
            seconds: -1,
            nanos: 0,
        };
        let mut nanos = DateTime64::<9>::default();
        nanos.push(Some(&year_2286));
        let mut millis = DateTime64::<3>::default();
        millis.push(Some(&year_2286));
        let mut secs = DateTime::default();
        secs.push(Some(&year_2286));
        secs.push(Some(&before_1970));
        secs.push(-5_i64);

        assert_eq!(nanos.0, [i64::MAX]);
        assert_eq!(millis.0, [10_000_000_000_000]);
        assert_eq!(secs.0, [u32::MAX, 0, 0]);
    }
}
