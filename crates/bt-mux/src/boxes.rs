use std::io;

use bt_num::saturate;

pub(crate) type FourCc = [u8; 4];

#[derive(Default)]
pub(crate) struct Out {
    pub(crate) buf: Vec<u8>,
}

impl Out {
    pub(crate) fn u8(&mut self, val: u8) {
        self.buf.push(val);
    }

    pub(crate) fn u16(&mut self, val: u16) {
        self.buf.extend_from_slice(&val.to_be_bytes());
    }

    pub(crate) fn i16(&mut self, val: i16) {
        self.buf.extend_from_slice(&val.to_be_bytes());
    }

    pub(crate) fn u24(&mut self, val: u32) {
        self.buf.extend_from_slice(&val.to_be_bytes()[1..]);
    }

    pub(crate) fn u32(&mut self, val: u32) {
        self.buf.extend_from_slice(&val.to_be_bytes());
    }

    pub(crate) fn i32(&mut self, val: i32) {
        self.buf.extend_from_slice(&val.to_be_bytes());
    }

    pub(crate) fn u64(&mut self, val: u64) {
        self.buf.extend_from_slice(&val.to_be_bytes());
    }

    pub(crate) fn i64(&mut self, val: i64) {
        self.buf.extend_from_slice(&val.to_be_bytes());
    }

    pub(crate) fn bytes(&mut self, slice: &[u8]) {
        self.buf.extend_from_slice(slice);
    }

    pub(crate) fn zeros(&mut self, count: usize) {
        self.buf.resize(self.buf.len() + count, 0);
    }

    pub(crate) fn boxed(&mut self, kind: FourCc, body: impl FnOnce(&mut Out)) {
        let start = self.buf.len();
        self.u32(0);
        self.bytes(&kind);
        body(self);
        let size = u32::try_from(self.buf.len() - start).expect("box larger than 4 GiB");
        self.buf[start..start + 4].copy_from_slice(&size.to_be_bytes());
    }

    pub(crate) fn full(
        &mut self,
        kind: FourCc,
        version: u8,
        flags: u32,
        body: impl FnOnce(&mut Out),
    ) {
        self.boxed(kind, |out| {
            out.u8(version);
            out.u24(flags);
            body(out);
        });
    }
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

pub(crate) struct Cursor<'buf> {
    data: &'buf [u8],
    pos: usize,
}

impl<'buf> Cursor<'buf> {
    pub(crate) fn new(data: &'buf [u8]) -> Cursor<'buf> {
        Cursor { data, pos: 0 }
    }

    pub(crate) fn remaining(&self) -> &'buf [u8] {
        &self.data[self.pos.min(self.data.len())..]
    }

    pub(crate) fn take(&mut self, count: usize) -> io::Result<&'buf [u8]> {
        let end = self
            .pos
            .checked_add(count)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| invalid("A box in the file is cut short."))?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(crate) fn skip(&mut self, count: usize) -> io::Result<()> {
        self.take(count).map(|_| ())
    }

    pub(crate) fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().unwrap_or_default(),
        ))
    }

    pub(crate) fn u24(&mut self) -> io::Result<u32> {
        let bytes = self.take(3)?;
        Ok(u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]))
    }

    pub(crate) fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().unwrap_or_default(),
        ))
    }

    pub(crate) fn i32(&mut self) -> io::Result<i32> {
        Ok((self.u32()?).cast_signed())
    }

    pub(crate) fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_be_bytes(
            self.take(8)?.try_into().unwrap_or_default(),
        ))
    }

    pub(crate) fn i64(&mut self) -> io::Result<i64> {
        Ok((self.u64()?).cast_signed())
    }

    pub(crate) fn fourcc(&mut self) -> io::Result<FourCc> {
        Ok(self.take(4)?.try_into().unwrap_or_default())
    }

    pub(crate) fn full_header(&mut self) -> io::Result<(u8, u32)> {
        let version = self.u8()?;
        let flags = self.u24()?;
        Ok((version, flags))
    }
}

pub(crate) struct Children<'buf> {
    cursor: Cursor<'buf>,
}

pub(crate) fn children(data: &[u8]) -> Children<'_> {
    Children {
        cursor: Cursor::new(data),
    }
}

impl<'buf> Iterator for Children<'buf> {
    type Item = io::Result<(FourCc, &'buf [u8])>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor.remaining().len() < 8 {
            return None;
        }
        Some(self.read_one())
    }
}

impl<'buf> Children<'buf> {
    fn read_one(&mut self) -> io::Result<(FourCc, &'buf [u8])> {
        let available = saturate::<u64, _>(self.cursor.remaining().len());
        let size = u64::from(self.cursor.u32()?);
        let kind = self.cursor.fourcc()?;
        let (header, size) = match size {
            0 => (8, available),
            1 => (16, self.cursor.u64()?),
            box_size => (8, box_size),
        };
        if size < header || size > available {
            self.cursor.pos = self.cursor.data.len();
            return Err(invalid("A box in the file has a bad size."));
        }
        let body = self.cursor.take(saturate::<usize, _>(size - header))?;
        Ok((kind, body))
    }
}

pub(crate) fn find(data: &[u8], kind: FourCc) -> io::Result<Option<&[u8]>> {
    for child in children(data) {
        let (box_kind, body) = child?;
        if box_kind == kind {
            return Ok(Some(body));
        }
    }
    Ok(None)
}

pub(crate) fn find_path<'buf>(
    data: &'buf [u8],
    path: &[&FourCc],
) -> io::Result<Option<&'buf [u8]>> {
    let mut current = data;
    for kind in path {
        match find(current, **kind)? {
            Some(body) => current = body,
            None => return Ok(None),
        }
    }
    Ok(Some(current))
}

pub(crate) fn rescale(value: i128, from: u32, to: u32) -> i64 {
    let from = i128::from(from);
    let scaled = value * i128::from(to);
    let rounded = if scaled >= 0 {
        (scaled + from / 2) / from
    } else {
        (scaled - from / 2) / from
    };
    saturate::<i64, _>(rounded)
}

pub(crate) fn gcd(left: u64, right: u64) -> u64 {
    if right == 0 {
        left
    } else {
        gcd(right, left % right)
    }
}
