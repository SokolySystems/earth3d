//! Bounds-checked, read-only FlatBuffers access for the few tables the FlatGeobuf tile index uses.

/// A byte buffer holding one flatbuffer.
#[derive(Clone, Copy)]
pub(super) struct Buf<'a>(pub(super) &'a [u8]);

/// Absolute position of a table inside its [`Buf`].
#[derive(Clone, Copy)]
pub(super) struct Table<'a> {
    buf: Buf<'a>,
    pos: usize,
}

impl<'a> Buf<'a> {
    fn bytes<const N: usize>(self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }

    pub(super) fn u16_at(self, at: usize) -> Option<u16> {
        self.bytes(at).map(u16::from_le_bytes)
    }

    pub(super) fn u32_at(self, at: usize) -> Option<u32> {
        self.bytes(at).map(u32::from_le_bytes)
    }

    fn i32_at(self, at: usize) -> Option<i32> {
        self.bytes(at).map(i32::from_le_bytes)
    }

    pub(super) fn f64_at(self, at: usize) -> Option<f64> {
        self.bytes(at).map(f64::from_le_bytes)
    }

    /// Follows the root offset at the start of the buffer.
    pub(super) fn root(self) -> Option<Table<'a>> {
        let pos = usize::try_from(self.u32_at(0)?).ok()?;
        Some(Table { buf: self, pos })
    }
}

impl<'a> Table<'a> {
    /// Absolute position of field `index`, or `None` when it is absent (default value).
    fn field_pos(self, index: usize) -> Option<usize> {
        let back = isize::try_from(self.buf.i32_at(self.pos)?).ok()?;
        let vtable = self.pos.checked_add_signed(back.checked_neg()?)?;
        let slot = 4_usize.checked_add(index.checked_mul(2)?)?;
        if slot >= usize::from(self.buf.u16_at(vtable)?) {
            return None;
        }
        let offset = usize::from(self.buf.u16_at(vtable.checked_add(slot)?)?);
        (offset != 0).then(|| self.pos.checked_add(offset))?
    }

    fn follow(self, at: usize) -> Option<usize> {
        at.checked_add(usize::try_from(self.buf.u32_at(at)?).ok()?)
    }

    pub(super) fn u16_field(self, index: usize) -> Option<u16> {
        self.buf.u16_at(self.field_pos(index)?)
    }

    pub(super) fn i32_field(self, index: usize) -> Option<i32> {
        self.buf.i32_at(self.field_pos(index)?)
    }

    pub(super) fn u8_field(self, index: usize) -> Option<u8> {
        self.buf.0.get(self.field_pos(index)?).copied()
    }

    pub(super) fn u64_field(self, index: usize) -> Option<u64> {
        self.buf
            .bytes(self.field_pos(index)?)
            .map(u64::from_le_bytes)
    }

    pub(super) fn table_field(self, index: usize) -> Option<Self> {
        let pos = self.follow(self.field_pos(index)?)?;
        Some(Self { buf: self.buf, pos })
    }

    pub(super) fn str_field(self, index: usize) -> Option<&'a str> {
        let bytes = self.bytes_field(index, 1)?;
        core::str::from_utf8(bytes).ok()
    }

    /// Vector of fixed-size scalars as raw bytes (`element_size` bytes each).
    pub(super) fn bytes_field(self, index: usize, element_size: usize) -> Option<&'a [u8]> {
        let vec = self.follow(self.field_pos(index)?)?;
        let len = usize::try_from(self.buf.u32_at(vec)?).ok()?;
        let start = vec.checked_add(4)?;
        self.buf
            .0
            .get(start..start.checked_add(len.checked_mul(element_size)?)?)
    }

    /// Vector of tables, as the tables themselves.
    pub(super) fn table_vec_field(self, index: usize) -> Option<Vec<Self>> {
        let vec = self.follow(self.field_pos(index)?)?;
        let len = usize::try_from(self.buf.u32_at(vec)?).ok()?;
        (0..len)
            .map(|i| {
                let slot = vec.checked_add(4)?.checked_add(i.checked_mul(4)?)?;
                Some(Self {
                    buf: self.buf,
                    pos: self.follow(slot)?,
                })
            })
            .collect()
    }
}
