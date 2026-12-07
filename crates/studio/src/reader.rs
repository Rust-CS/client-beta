use crate::StudioError;

/// Bounds-checked little-endian reads at absolute offsets.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data }
    }

    pub fn bytes(
        &self,
        at: usize,
        len: usize,
        what: &'static str,
    ) -> Result<&'a [u8], StudioError> {
        at.checked_add(len)
            .and_then(|end| self.data.get(at..end))
            .ok_or(StudioError::OutOfBounds(what))
    }

    fn array<const N: usize>(&self, at: usize) -> Result<[u8; N], StudioError> {
        Ok(self.bytes(at, N, "record")?.try_into().unwrap())
    }

    pub fn i32(&self, at: usize) -> Result<i32, StudioError> {
        self.array(at).map(i32::from_le_bytes)
    }

    pub fn u16(&self, at: usize) -> Result<u16, StudioError> {
        self.array(at).map(u16::from_le_bytes)
    }

    pub fn i16(&self, at: usize) -> Result<i16, StudioError> {
        self.array(at).map(i16::from_le_bytes)
    }

    pub fn f32(&self, at: usize) -> Result<f32, StudioError> {
        self.array(at).map(f32::from_le_bytes)
    }

    pub fn f32s<const N: usize>(&self, at: usize) -> Result<[f32; N], StudioError> {
        let mut out = [0.0; N];
        for (index, value) in out.iter_mut().enumerate() {
            *value = self.f32(at + index * 4)?;
        }
        Ok(out)
    }

    pub fn vec3(&self, at: usize) -> Result<[f32; 3], StudioError> {
        self.f32s(at)
    }

    /// A NUL-padded name field.
    pub fn name(&self, at: usize, len: usize) -> Result<String, StudioError> {
        let bytes = self.bytes(at, len, "name")?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(len);
        Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    /// An `int` that has to be a count or an offset.
    pub fn count(&self, at: usize, what: &'static str) -> Result<usize, StudioError> {
        usize::try_from(self.i32(at)?).map_err(|_| StudioError::BadCount(what))
    }

    /// A `count, offset` pair at `at`, checked to fit `count` records.
    pub fn table(
        &self,
        at: usize,
        record: usize,
        what: &'static str,
    ) -> Result<(usize, usize), StudioError> {
        let count = self.count(at, what)?;
        let offset = self.count(at + 4, what)?;
        let size = count
            .checked_mul(record)
            .ok_or(StudioError::BadCount(what))?;
        if count > 0 {
            self.bytes(offset, size, what)?;
        }
        Ok((count, offset))
    }
}
