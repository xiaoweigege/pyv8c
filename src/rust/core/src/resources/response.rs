//! Shared decoder for the built-in HTTP completion payload.
use crate::error::ErrorCode;

pub struct HttpResponseView<'a> {
    pub status: u16,
    pub url: &'a [u8],
    pub headers: Vec<(&'a [u8], &'a [u8])>,
    pub body: &'a [u8],
}

fn invalid() -> ErrorCode {
    ErrorCode::InvalidArgument
}

fn take<'a>(data: &mut &'a [u8], count: usize) -> Result<&'a [u8], ErrorCode> {
    let (head, tail) = data.split_at_checked(count).ok_or_else(invalid)?;
    *data = tail;
    Ok(head)
}

fn number(data: &mut &[u8]) -> Result<usize, ErrorCode> {
    Ok(u32::from_le_bytes(take(data, 4)?.try_into().expect("four bytes")) as usize)
}

fn field<'a>(data: &mut &'a [u8]) -> Result<&'a [u8], ErrorCode> {
    let size = number(data)?;
    take(data, size)
}

pub fn decode_view(mut data: &[u8]) -> Result<HttpResponseView<'_>, ErrorCode> {
    if take(&mut data, 4)? != b"HPR1" {
        return Err(invalid());
    }
    let status = u16::from_le_bytes(take(&mut data, 2)?.try_into().expect("two bytes"));
    let url = field(&mut data)?;
    std::str::from_utf8(url).map_err(|_| invalid())?;
    let count = number(&mut data)?;
    let mut headers = Vec::with_capacity(count);
    for _ in 0..count {
        let name = field(&mut data)?;
        let value = field(&mut data)?;
        std::str::from_utf8(name).map_err(|_| invalid())?;
        headers.push((name, value));
    }
    Ok(HttpResponseView {
        status,
        url,
        headers,
        body: data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field(out: &mut Vec<u8>, data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    #[test]
    fn decodes_headers_and_binary_body() {
        let mut bytes = b"HPR1".to_vec();
        bytes.extend_from_slice(&200u16.to_le_bytes());
        field(&mut bytes, b"https://example.test/");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        field(&mut bytes, b"content-type");
        field(&mut bytes, b"text/plain");
        bytes.extend_from_slice(&[0, 255]);
        let value = decode_view(&bytes).unwrap();
        assert_eq!(value.status, 200);
        assert_eq!(
            value.headers,
            [(b"content-type".as_slice(), b"text/plain".as_slice())]
        );
        assert_eq!(value.body, [0, 255]);
    }
    #[test]
    fn rejects_truncation_and_invalid_utf8_metadata() {
        assert!(decode_view(b"HPR1").is_err());
        let mut bytes = b"HPR1".to_vec();
        bytes.extend_from_slice(&200u16.to_le_bytes());
        field(&mut bytes, &[0xff]);
        assert!(decode_view(&bytes).is_err());
    }
}
