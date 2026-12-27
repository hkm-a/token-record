//! 展示用数字格式化（与旧前端 animations.js 的规则保持一致）。

pub fn format_compact(n: u64) -> String {
    let v = n as f64;
    if v >= 1e11 {
        format!("{:.0}B", v / 1e9)
    } else if v >= 1e10 {
        format!("{:.1}B", v / 1e9)
    } else if v >= 1e9 {
        format!("{:.2}B", v / 1e9)
    } else if v >= 1e8 {
        format!("{:.0}M", v / 1e6)
    } else if v >= 1e7 {
        format!("{:.1}M", v / 1e6)
    } else if v >= 1e6 {
        format!("{:.2}M", v / 1e6)
    } else if v >= 1e4 {
        format!("{:.1}K", v / 1e3)
    } else if v >= 1e3 {
        format!("{:.2}K", v / 1e3)
    } else {
        n.to_string()
    }
}

/// 金额：小于 1 美元保留 4 位；100 以上取整并带千分位。
pub fn format_money(n: f64) -> String {
    let v = if n.is_finite() { n.max(0.0) } else { 0.0 };
    if v == 0.0 {
        return "$0".to_string();
    }
    if v < 1.0 {
        return format!("${v:.4}");
    }
    if v < 100.0 {
        return format!("${v:.2}");
    }
    let digits = v.round() as u64;
    let s = digits.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 1);
    out.push('$');
    let len = s.len();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_matches_frontend_rules() {
        assert_eq!(format_compact(0), "0");
        assert_eq!(format_compact(999), "999");
        assert_eq!(format_compact(1_500), "1.50K");
        assert_eq!(format_compact(15_000), "15.0K");
        assert_eq!(format_compact(6_860_000), "6.86M");
        assert_eq!(format_compact(123_456_789), "123M");
        assert_eq!(format_compact(2_500_000_000), "2.50B");
    }

    #[test]
    fn money_matches_frontend_rules() {
        assert_eq!(format_money(0.0), "$0");
        assert_eq!(format_money(0.1234), "$0.1234");
        assert_eq!(format_money(2.44), "$2.44");
        assert_eq!(format_money(1234.5), "$1,235");
    }
}
