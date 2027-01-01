//! Date and time values against RFC 5322 sections 3.3 and 4.3 and erratum 6639.

use mxkit::message::date::{DateTime, parse_date_time};
use mxkit::message::structured::StructuredError;

fn date(body: &str) -> DateTime {
    parse_date_time(body.as_bytes()).expect(body)
}

fn parts(d: &DateTime) -> (u16, u8, u8, u8, u8, u8, i32) {
    (
        d.year(),
        d.month(),
        d.day(),
        d.hour(),
        d.minute(),
        d.second(),
        d.offset_minutes(),
    )
}

#[test]
fn date_time() {
    // Appendix A of RFC 5322.
    let d = date("Fri, 21 Nov 1997 09:55:06 -0600");
    assert_eq!(parts(&d), (1997, 11, 21, 9, 55, 6, -360));
    assert_eq!((d.weekday(), d.weekday_mismatch()), (5, false));
    assert_eq!(d.unix_seconds(), 880_127_706);
    assert_eq!(date("Thu, 1 Jan 1970 00:00:00 +0000").unix_seconds(), 0);
    assert_eq!(
        date("29 Feb 2000 23:59:60 +0530").unix_seconds(),
        951_848_999 + 1
    );
    let spread = "Thu,\t13\t  Feb\t 1969\t  23:32\t -0330 (Newfoundland Time)";
    assert_eq!(parts(&date(spread)), (1969, 2, 13, 23, 32, 0, -210));

    // Section 4.3: short years, comments between the tokens, named zones.
    assert_eq!(
        parts(&date("21 Nov 97 09:55:06 GMT")),
        (1997, 11, 21, 9, 55, 6, 0)
    );
    assert_eq!(date("1 Jan 49 00:00 UT").year(), 2049);
    assert_eq!(date("1 Jan 50 00:00 UT").year(), 1950);
    assert_eq!(date("1 Jan 123 00:00 UT").year(), 2023);
    let odd = "Fri (x), 21 (y) nov (z) 1997 09 : 55 (s) : 06 (w) pDt (v)";
    assert_eq!(parts(&date(odd)), (1997, 11, 21, 9, 55, 6, -420));
    for (zone, offset) in [
        ("EDT", -4),
        ("EST", -5),
        ("CDT", -5),
        ("CST", -6),
        ("MDT", -6),
        ("MST", -7),
        ("PDT", -7),
        ("PST", -8),
    ] {
        let d = date(&format!("1 Jan 2021 00:00 {zone}"));
        assert_eq!((d.offset_minutes(), d.zone_unknown()), (offset * 60, false));
    }
    // Erratum 6639: space before an obsolete zone, or none.
    assert_eq!(date("Mon, 12 Jul 2021 18:32:01 GMT").offset_minutes(), 0);
    assert_eq!(date("12 Jul 2021 18:32:01GMT").offset_minutes(), 0);
    // Military letters, unknown names and -0000 say nothing about the local zone.
    for zone in ["-0000", "A", "z", "CEST", "XYZ"] {
        let d = date(&format!("1 Jan 2021 12:00 {zone}"));
        assert_eq!((d.offset_minutes(), d.zone_unknown()), (0, true), "{zone}");
    }
    assert!(!date("1 Jan 2021 12:00 +0000").zone_unknown());
    // A wrong day of the week is reported, not repaired.
    let wrong = date("Mon, 21 Nov 1997 09:55:06 -0600");
    assert!(wrong.weekday_mismatch());
    assert_eq!(wrong.day(), 21);
}

#[test]
fn refuses_what_is_no_date() {
    let syntax = [
        "",
        "Fri",
        "Fri 21 Nov 1997 09:55 +0000",
        "Fry, 21 Nov 1997 09:55 +0000",
        "21 November 1997 09:55 +0000",
        "21 Nov 1997 9:55 +0000",
        "21 Nov 1997 09:5 +0000",
        "21 Nov 1997 09:55",
        "21 Nov 1997 09:55+0000",
        "21 Nov 1997 09:55 +000",
        "21 Nov 1997 09:55 +00000",
        "21 Nov 1997 09:55 J",
        "21 Nov 1997 09:55 +0000 x",
        "21 Nov 1 09:55 +0000",
        "021 Nov 1997 09:55 +0000",
        "199709:55 +0000",
        "21 Nov 1997 09:55 (+0000",
    ];
    for body in syntax {
        assert_eq!(
            parse_date_time(body.as_bytes()),
            Err(StructuredError::Syntax),
            "{body:?}"
        );
    }
    let range = [
        "0 Nov 1997 09:55 +0000",
        "31 Nov 1997 09:55 +0000",
        "29 Feb 1900 09:55 +0000",
        "29 Feb 2021 09:55 +0000",
        "1 Jan 1899 09:55 +0000",
        "1 Jan 10000 09:55 +0000",
        "1 Jan 99999999999999999999 09:55 +0000",
        "1 Jan 2021 24:00 +0000",
        "1 Jan 2021 23:60 +0000",
        "1 Jan 2021 23:59:61 +0000",
        "1 Jan 2021 23:59 +0060",
    ];
    for body in range {
        assert_eq!(
            parse_date_time(body.as_bytes()),
            Err(StructuredError::Range),
            "{body:?}"
        );
    }
    assert_eq!(
        parse_date_time(b"1 Jan 2021 00:00 +0000\r\n"),
        Err(StructuredError::ControlCharacter)
    );
    assert_eq!(
        parse_date_time(&vec![b' '; 4097]),
        Err(StructuredError::TooLong { limit: 4096 })
    );
}

#[test]
fn written_dates_read_back() {
    let write = |seconds, offset| {
        DateTime::from_unix_seconds(seconds, offset)
            .unwrap()
            .to_string()
    };
    assert_eq!(write(880_127_706, -360), "Fri, 21 Nov 1997 09:55:06 -0600");
    assert_eq!(write(0, 0), "Thu, 1 Jan 1970 00:00:00 +0000");
    assert_eq!(write(0, -30), "Wed, 31 Dec 1969 23:30:00 -0030");
    assert_eq!(write(951_782_400, 330), "Tue, 29 Feb 2000 05:30:00 +0530");
    for text in [
        "Mon, 1 Jan 1900 00:00:00 +9959",
        "Fri, 31 Dec 9999 23:59:60 -9959",
        "Mon, 28 Dec 2026 09:05:00 -0000",
    ] {
        assert_eq!(date(text).to_string(), text);
    }
    // Every day of four centuries, and both ends of the range, agree with the reading side.
    let ends = [-2_208_988_800, 253_402_300_799];
    for seconds in (0..146_097).map(|d| d * 86_400 - 2_000_000_000).chain(ends) {
        let made = DateTime::from_unix_seconds(seconds, 0).unwrap();
        assert_eq!(made.unix_seconds(), seconds);
        assert_eq!(date(&made.to_string()), made);
    }
}

#[test]
fn a_date_that_does_not_exist_cannot_be_made() {
    let range = Err(StructuredError::Range);
    for (y, mo, d, h, mi, s, offset) in [
        (1899, 1, 1, 0, 0, 0, 0),
        (10_000, 1, 1, 0, 0, 0, 0),
        (2026, 0, 1, 0, 0, 0, 0),
        (2026, 13, 1, 0, 0, 0, 0),
        (2026, 1, 0, 0, 0, 0, 0),
        (2026, 2, 29, 0, 0, 0, 0),
        (2026, 1, 1, 24, 0, 0, 0),
        (2026, 1, 1, 0, 60, 0, 0),
        (2026, 1, 1, 0, 0, 61, 0),
        (2026, 1, 1, 0, 0, 0, 6000),
        (2026, 1, 1, 0, 0, 0, i32::MIN),
    ] {
        assert_eq!(DateTime::new(y, mo, d, h, mi, s, offset), range);
    }
    for (seconds, offset) in [
        (i64::MAX, 1),
        (i64::MIN, -1),
        (i64::MAX, 0),
        (i64::MIN, 0),
        (-2_208_988_801, 0),
        (253_402_300_800, 0),
        (0, i32::MAX),
    ] {
        assert_eq!(DateTime::from_unix_seconds(seconds, offset), range);
    }
}
