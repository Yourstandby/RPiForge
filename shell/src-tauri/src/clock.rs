//! 极小的日期工具：只把毫秒时间戳转成 ISO-8601 UTC（UI 用它排序与显示日期）。
//! 不引时间库，省一个依赖与一次编译。

pub fn iso_from_ms(ms: i64) -> String {
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant 的 days → civil 算法（1970-01-01 起算）。
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::iso_from_ms;

    #[test]
    fn epoch_and_known_dates() {
        assert_eq!(iso_from_ms(0), "1970-01-01T00:00:00Z");
        // 2026-12-04T08:00:00Z（2026-01-01T00:00:00Z = 1767225600s，+337 天 + 8 小时）
        assert_eq!(iso_from_ms(1_796_371_200_000), "2026-12-04T08:00:00Z");
        assert_eq!(iso_from_ms(1_796_373_601_320), "2026-12-04T08:40:01Z");
    }
}
