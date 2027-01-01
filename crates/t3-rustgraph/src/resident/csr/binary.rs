//! Private, versioned value encoding. Never persist pointers, padding or hash seeds.
use super::*;
use std::collections::HashSet;

pub(super) trait Binary: Sized {
    fn put(&self, out: &mut Vec<u8>);
    fn get(input: &mut &[u8]) -> Option<Self>;
}

macro_rules! number {
    ($($ty:ty),*) => {$(
        impl Binary for $ty {
            fn put(&self, out: &mut Vec<u8>) { out.extend_from_slice(&self.to_le_bytes()); }
            fn get(input: &mut &[u8]) -> Option<Self> {
                Some(Self::from_le_bytes(input.split_off(..size_of::<Self>())?.try_into().ok()?))
            }
        }
    )*};
}
number!(u16, u32, u64, f64);
impl Binary for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        match input.split_off_first()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}
impl Binary for usize {
    fn put(&self, out: &mut Vec<u8>) {
        (*self as u64).put(out);
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        u64::get(input)?.try_into().ok()
    }
}
impl Binary for Box<str> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        out.extend_from_slice(self.as_bytes());
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        let n = usize::get(input)?;
        Some(std::str::from_utf8(input.split_off(..n)?).ok()?.into())
    }
}
impl Binary for String {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        out.extend_from_slice(self.as_bytes());
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        Some(Box::<str>::get(input)?.into())
    }
}
impl<A: Binary, B: Binary> Binary for (A, B) {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
        self.1.put(out);
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        Some((A::get(input)?, B::get(input)?))
    }
}
impl Binary for [u32; 3] {
    fn put(&self, out: &mut Vec<u8>) {
        for v in self {
            v.put(out)
        }
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        Some([u32::get(input)?, u32::get(input)?, u32::get(input)?])
    }
}
fn count(input: &mut &[u8]) -> Option<usize> {
    let len = usize::get(input)?;
    (len <= input.len()).then_some(len)
}
impl<T: Binary + Eq + std::hash::Hash> Binary for HashSet<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        for item in self {
            item.put(out)
        }
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        let n = count(input)?;
        (0..n).map(|_| T::get(input)).collect()
    }
}
impl<T: Binary> Binary for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        for item in self {
            item.put(out)
        }
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        let n = count(input)?;
        let mut v = Vec::with_capacity(n.min(input.len() / size_of::<T>()));
        for _ in 0..n {
            v.push(T::get(input)?);
        }
        Some(v)
    }
}
impl<T: Binary> Binary for Box<[T]> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        for item in self {
            item.put(out)
        }
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        Some(Vec::<T>::get(input)?.into_boxed_slice())
    }
}
impl<K: Binary + Eq + std::hash::Hash, V: Binary> Binary for HashMap<K, V> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        for (k, v) in self {
            k.put(out);
            v.put(out)
        }
    }
    fn get(input: &mut &[u8]) -> Option<Self> {
        let n = count(input)?;
        let mut map = Self::with_capacity(n.min(input.len() / size_of::<(K, V)>()));
        for _ in 0..n {
            map.insert(K::get(input)?, V::get(input)?);
        }
        (map.len() == n).then_some(map)
    }
}
macro_rules! record {
    ($ty:ident, $($field:ident),+ $(,)?) => {
        impl Binary for $ty {
            fn put(&self,out:&mut Vec<u8>){$(self.$field.put(out);)+}
            fn get(input:&mut &[u8])->Option<Self>{Some(Self{$($field: Binary::get(input)?,)+})}
        }
    };
}
pub(super) use record;
record!(StringPool, data, offsets);
record!(
    FileRecord,
    path_str,
    lang_str,
    module_str,
    line_count,
    symbol_count,
    flags
);
record!(
    SymbolRecord,
    id_str,
    file,
    name_str,
    qname_str,
    kind_str,
    sig_str,
    vis_str,
    line_start,
    line_end,
    line_span,
    param_count,
    caller_count,
    callee_count,
    rank_bits,
    flags
);
record!(
    EdgeRecord,
    src_node,
    dst_node_or_none,
    src_file,
    dst_name_str,
    dst_qname_str,
    dst_rel_str,
    dst_qual_str,
    line,
    kind_bits,
    conf_x1000
);
record!(PackedIndex, map, data);
record!(
    Csr,
    fts_external,
    decl_fps,
    by_body_fp,
    contract_sites,
    contracts_by_key,
    contracts_by_owner,
    cochange,
    co_by_file,
    file_shas,
    complete,
    has_decls,
    pool,
    files,
    symbols,
    edges,
    sites,
    outgoing_offsets,
    incoming_offsets,
    incoming_edge_ids,
    unresolved_by_dst_name,
    by_destination,
    heritage_children,
    by_name_lower,
    by_qname_lower,
    by_token,
    by_file,
    by_id,
    hidden,
    dictionary,
    postings,
    docs,
    doc_lengths,
    avg_length,
    corpus_size,
    extra_df,
    reexport_files,
    reexport_edges,
    test_imports_by_dst,
    imports,
    anchors,
    tokens
);
record!(
    Loaded,
    csr,
    hub_symbols,
    hub_positions,
    visible_edges,
    file_sizes,
    dup_groups
);
