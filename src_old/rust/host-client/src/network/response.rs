use crate::error::{Error, Result};
use crate::protocol::Status;
#[derive(Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
}
fn invalid() -> Error {
    Error {
        status: Status::InvalidArgument as i32,
        message: "invalid HPR1 response".into(),
    }
}
fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (a, b) = data.split_at_checked(n).ok_or_else(invalid)?;
    *data = b;
    Ok(a)
}
fn number(data: &mut &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(take(data, 4)?.try_into().expect("fixed size")) as usize)
}
fn field<'a>(data: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = number(data)?;
    take(data, n)
}
pub fn decode(mut data: &[u8]) -> Result<HttpResponse> {
    if take(&mut data, 4)? != b"HPR1" {
        return Err(invalid());
    }
    let status = u16::from_le_bytes(take(&mut data, 2)?.try_into().expect("fixed size"));
    let url = std::str::from_utf8(field(&mut data)?)
        .map_err(|_| invalid())?
        .to_owned();
    let mut headers = Vec::new();
    for _ in 0..number(&mut data)? {
        headers.push((
            std::str::from_utf8(field(&mut data)?)
                .map_err(|_| invalid())?
                .to_owned(),
            field(&mut data)?.to_vec(),
        ))
    }
    Ok(HttpResponse {
        status,
        url,
        headers,
        body: data.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field(out: &mut Vec<u8>, data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data)
    }
    #[test]
    fn parses_repeated_binary_headers_and_body() {
        let mut x = b"HPR1".to_vec();
        x.extend_from_slice(&200u16.to_le_bytes());
        field(&mut x, b"https://example.test/");
        x.extend_from_slice(&2u32.to_le_bytes());
        field(&mut x, b"set-cookie");
        field(&mut x, b"a=1");
        field(&mut x, b"set-cookie");
        field(&mut x, b"b=2");
        x.extend_from_slice(&[0, 255]);
        let r = decode(&x).unwrap();
        assert_eq!(r.headers.len(), 2);
        assert_eq!(r.body, [0, 255]);
    }
    #[test]
    fn rejects_truncated_and_invalid_utf8() {
        assert!(decode(b"HPR1").is_err());
        let mut x = b"HPR1".to_vec();
        x.extend_from_slice(&200u16.to_le_bytes());
        field(&mut x, &[0xff]);
        assert!(decode(&x).is_err());
    }
}
