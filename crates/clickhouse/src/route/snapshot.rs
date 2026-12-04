use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::{Value, json};

use crate::route::column::{
    Arr, Col, Column, DateTime, DateTime64, Decimal, FixedOwned, FixedStr, MapCol, Nullable, StrCol, U256Le,
    UInt256,
};

pub(crate) type Row = serde_json::Map<String, Value>;

pub(crate) trait Snap {
    fn snap(&self, i: usize) -> Value;

    fn snap_nullable(&self, i: usize) -> Value {
        self.snap(i)
    }
}

macro_rules! snap_number {
    ($($ty:ty),*) => {
        $(
            impl Snap for Col<$ty> {
                fn snap(&self, i: usize) -> Value {
                    json!(self.0[i])
                }
            }
        )*
    };
}

snap_number!(bool, u8, u16, u32, u64, i8, i16, i32, i64, f32, f64);

impl Snap for Col<u128> {
    fn snap(&self, i: usize) -> Value {
        Value::String(self.0[i].to_string())
    }
}

fn lossy_string(raw: &[u8]) -> Value {
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        out.push_str(chunk.valid());
        out.extend(std::iter::repeat_n('\u{FFFD}', chunk.invalid().len()));
    }
    Value::String(out)
}

fn ip_text(ip: Ipv6Addr) -> String {
    ip.to_ipv4_mapped()
        .map_or_else(|| ip.to_string(), |v4| v4.to_string())
}

impl Snap for Col<Ipv6Addr> {
    fn snap(&self, i: usize) -> Value {
        json!(self.0[i].octets())
    }

    fn snap_nullable(&self, i: usize) -> Value {
        Value::String(ip_text(self.0[i]))
    }
}

impl Snap for Col<Ipv4Addr> {
    fn snap(&self, i: usize) -> Value {
        json!(u32::from(self.0[i]))
    }
}

impl Snap for Col<uuid::Uuid> {
    fn snap(&self, i: usize) -> Value {
        Value::String(self.0[i].to_string())
    }
}

impl Snap for StrCol {
    fn snap(&self, i: usize) -> Value {
        lossy_string(self.get(i))
    }
}

impl<const N: usize> Snap for FixedStr<N> {
    fn snap(&self, i: usize) -> Value {
        lossy_string(self.get(i))
    }
}

impl Snap for DateTime {
    fn snap(&self, i: usize) -> Value {
        json!(self.0[i])
    }
}

impl<const P: u8> Snap for DateTime64<P> {
    fn snap(&self, i: usize) -> Value {
        let v = i128::from(self.0[i]);
        if P == 9 {
            return json!(self.0[i]);
        }
        let millis = if P >= 3 {
            v / 10_i128.pow(u32::from(P - 3))
        } else {
            v * 10_i128.pow(u32::from(3 - P))
        };
        json!(millis as i64)
    }
}

fn u256_string(v: &U256Le) -> String {
    ruint::aliases::U256::from_le_bytes(v.0).to_string()
}

impl Snap for UInt256 {
    fn snap(&self, i: usize) -> Value {
        Value::String(u256_string(&self.0[i]))
    }
}

impl<const P: u8, const S: u8> Snap for Decimal<P, S> {
    fn snap(&self, i: usize) -> Value {
        let v = self.0[i];
        if S == 0 {
            return Value::String(v.to_string());
        }
        Value::String(format!(
            "{:.*}",
            usize::from(S),
            v as f64 / 10_f64.powi(i32::from(S))
        ))
    }
}

impl<C: Column + Snap> Snap for Nullable<C> {
    fn snap(&self, i: usize) -> Value {
        if self.is_null(i) {
            Value::Null
        } else {
            self.inner().snap_nullable(i)
        }
    }
}

pub(crate) trait SnapElem {
    fn snap_elem(&self) -> Value;
}

macro_rules! snap_elem_number {
    ($($ty:ty),*) => {
        $(
            impl SnapElem for $ty {
                fn snap_elem(&self) -> Value {
                    json!(self)
                }
            }
        )*
    };
}

snap_elem_number!(bool, u8, u16, u32, u64, i8, i16, i32, i64, f32, f64);

impl SnapElem for String {
    fn snap_elem(&self) -> Value {
        Value::String(self.clone())
    }
}

impl<const N: usize> SnapElem for FixedOwned<N> {
    fn snap_elem(&self) -> Value {
        lossy_string(&self.0)
    }
}

impl SnapElem for U256Le {
    fn snap_elem(&self) -> Value {
        let w = |k: usize| {
            let mut b = [0u8; 8];
            b.copy_from_slice(&self.0[k * 8..k * 8 + 8]);
            u64::from_le_bytes(b)
        };
        json!({"Low": {"Low": w(0), "High": w(1)}, "High": {"Low": w(2), "High": w(3)}})
    }
}

impl<T: SnapElem> SnapElem for Option<T> {
    fn snap_elem(&self) -> Value {
        self.as_ref().map_or(Value::Null, SnapElem::snap_elem)
    }
}

impl<T: SnapElem> SnapElem for Vec<T> {
    fn snap_elem(&self) -> Value {
        Value::Array(self.iter().map(SnapElem::snap_elem).collect())
    }
}

impl<T: SnapElem> Snap for Arr<T> {
    fn snap(&self, i: usize) -> Value {
        Value::Array(self.0[i].iter().map(SnapElem::snap_elem).collect())
    }
}

impl<K: ToString, V: SnapElem> Snap for MapCol<K, V> {
    fn snap(&self, i: usize) -> Value {
        Value::Object(
            self.0[i]
                .iter()
                .map(|(k, v)| (k.to_string(), v.snap_elem()))
                .collect(),
        )
    }
}
