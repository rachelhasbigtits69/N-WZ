//! User-facing words for MEGA SDK errors. `text`: maps an error code to its wording, keeping unknown codes and
//! messages.

use mega_rs::Error;

pub(crate) fn text(e: &Error) -> String {
    match e {
        Error::Api { code, message } => match code {
            -30 => "Sub-user encryption key missing",
            -29 => "Paywall – upgrade required",
            -28 => "Business account payment past due",
            -27 => "Master account only operation",
            -26 => "Two-factor authentication required",
            -25 => "Transfer rolled back",
            -24 => "Transfer quota exceeded, wait before retrying",
            -23 => "SSL/TLS connection error",
            -22 => "Invalid application key",
            -21 => "Read error",
            -20 => "Write error",
            -19 => "Too many connections",
            -18 => "Temporarily unavailable",
            -17 => "Storage quota exceeded",
            -16 => "Account or file(s) blocked/banned",
            -15 => "Session expired or decryption key error",
            -14 => "Encryption/decryption error",
            -13 => "Incomplete transfer",
            -12 => "File(s) already exist",
            -11 => "File(s) Access Denied",
            -10 => "Circular linkage detected",
            -9 => "File(s) not found or deleted",
            -8 => "Resource expired",
            -7 => "Out of range",
            -6 => "Too many requests",
            -5 => "Transfer failed",
            -4 => "Rate limit exceeded, slowing down",
            -3 => "Temporary failure, retrying",
            -2 => "Bad arguments",
            -1 => "Internal error",
            _ => return format!("{code} {message}"),
        }
        .to_owned(),
        Error::OverQuota(message) => format!("TransferTempError: Over quota: {message}"),
        Error::Shim(message) => format!("Internal error: {message}"),
        Error::Cancelled | Error::NotBuilt => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use mega_rs::Error;

    use super::text;

    #[test]
    fn sdk_codes_read_as_wzml_x_words() {
        let table = [
            (-30, "Sub-user encryption key missing"),
            (-29, "Paywall – upgrade required"),
            (-28, "Business account payment past due"),
            (-27, "Master account only operation"),
            (-26, "Two-factor authentication required"),
            (-25, "Transfer rolled back"),
            (-24, "Transfer quota exceeded, wait before retrying"),
            (-23, "SSL/TLS connection error"),
            (-22, "Invalid application key"),
            (-21, "Read error"),
            (-20, "Write error"),
            (-19, "Too many connections"),
            (-18, "Temporarily unavailable"),
            (-17, "Storage quota exceeded"),
            (-16, "Account or file(s) blocked/banned"),
            (-15, "Session expired or decryption key error"),
            (-14, "Encryption/decryption error"),
            (-13, "Incomplete transfer"),
            (-12, "File(s) already exist"),
            (-11, "File(s) Access Denied"),
            (-10, "Circular linkage detected"),
            (-9, "File(s) not found or deleted"),
            (-8, "Resource expired"),
            (-7, "Out of range"),
            (-6, "Too many requests"),
            (-5, "Transfer failed"),
            (-4, "Rate limit exceeded, slowing down"),
            (-3, "Temporary failure, retrying"),
            (-2, "Bad arguments"),
            (-1, "Internal error"),
        ];
        for (code, word) in table {
            let e = Error::Api { code, message: "x".to_owned() };
            assert_eq!(text(&e), word, "{code}");
        }
        assert_eq!(text(&Error::Api { code: -99, message: "Odd".to_owned() }), "-99 Odd");
        assert_eq!(text(&Error::Shim("boom".to_owned())), "Internal error: boom");
        let quota = Error::OverQuota("Quota exceeded".to_owned());
        assert_eq!(text(&quota), "TransferTempError: Over quota: Quota exceeded");
    }
}
