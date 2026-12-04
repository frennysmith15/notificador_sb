use chrono::{Local, NaiveDate};
use regex::Regex;

pub fn sanitize_codigo(raw_code: &str) -> String {
    let trimmed = raw_code.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let re_prefijo =
        Regex::new(r"(?i)^(CIRCULAR\s+SB|CARTA\s+CIRCULAR|CIRCULAR|RESOLUCIÓN)\s*:\s*").unwrap();
    let re_espacios = Regex::new(r"\s+").unwrap();

    let sin_prefijo = re_prefijo.replace(trimmed, "");
    let limpio = re_espacios.replace_all(&sin_prefijo, " ");
    limpio.trim().to_uppercase()
}

pub fn sanitize_fecha(raw_date: &str) -> String {
    let hoy = Local::now().format("%Y-%m-%d").to_string();
    if raw_date.trim().is_empty() {
        return hoy;
    }

    let clean: String = raw_date.chars().filter(|c| !c.is_whitespace()).collect();
    let formatos = ["%d/%m/%Y", "%Y-%m-%d", "%d-%m-%Y"];

    for fmt in formatos {
        if let Ok(fecha) = NaiveDate::parse_from_str(&clean, fmt) {
            return fecha.format("%Y-%m-%d").to_string();
        }
    }
    hoy
}

pub fn sanitize_texto(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }

    let sin_nulos = text.replace('\0', "");
    let re_tabs = Regex::new(r"[ \t]+").unwrap();
    let re_saltos = Regex::new(r"\n\s*\n+").unwrap();

    let paso1 = re_tabs.replace_all(&sin_nulos, " ");
    let paso2 = re_saltos.replace_all(&paso1, "\n\n");
    paso2.trim().to_string()
}

pub fn determine_hierarchy(tipo: &str, codigo: &str) -> i32 {
    let t_low = format!("{} {}", tipo, codigo).to_lowercase();
    if t_low.contains("ley") {
        return 1;
    }
    if t_low.contains("reglamento") || t_low.contains("resoluci") {
        return 2;
    }
    if t_low.contains("circular") && !t_low.contains("carta") {
        return 3;
    }
    4
}
