use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::env;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DepartamentoImpactado {
    pub departamento_id: String,
    pub motivo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalisisNormativo {
    pub resumen_ejecutivo: String,
    pub aplica_a_aap: bool,
    pub justificacion_aplicabilidad: String,
    pub plazo_adecuacion_dias: Option<i32>,
    pub fecha_limite_adecuacion: Option<String>,
    pub departamentos_impactados: Vec<DepartamentoImpactado>,
}

#[derive(Deserialize)]
struct GeminiResponse {
    candidates: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Candidate {
    content: ContentOut,
}

#[derive(Deserialize)]
struct ContentOut {
    parts: Vec<PartOut>,
}

#[derive(Deserialize)]
struct PartOut {
    text: String,
}

pub fn analizar_norma_con_reintentos(
    client: &Client,
    codigo: &str,
    asunto: &str,
    texto_norma: &str,
) -> Result<AnalisisNormativo, Box<dyn std::error::Error>> {
    let api_key =
        env::var("GEMINI_API_KEY").map_err(|_| "Falta la variable de entorno GEMINI_API_KEY")?;

    let modelo = env::var("GEMINI_MODEL").unwrap_or_else(|_| "gemini-3.5-flash-lite".to_string());

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        modelo, api_key
    );

    // Recortamos si el PDF es gigantesco para evitar exceder límites innecesariamente
    let texto_recortado: String = texto_norma.chars().take(45_000).collect();

    let prompt = format!(
        "Eres un oficial de cumplimiento regulatorio en República Dominicana.\n\
         Analiza la siguiente disposición de la Superintendencia de Bancos (SB) y evalúa su impacto para una Asociación de Ahorros y Préstamos (AA&P).\n\n\
         Código: {}\n\
         Asunto: {}\n\n\
         Texto de la norma:\n{}",
        codigo, asunto, texto_recortado
    );

    let payload = json!({
        "contents": [{
            "parts": [{ "text": prompt }]
        }],
        "generationConfig": {
            "responseMimeType": "application/json",
            "responseSchema": {
                "type": "OBJECT",
                "properties": {
                    "resumen_ejecutivo": { "type": "STRING" },
                    "aplica_a_aap": { "type": "BOOLEAN" },
                    "justificacion_aplicabilidad": { "type": "STRING" },
                    "plazo_adecuacion_dias": { "type": "INTEGER", "nullable": true },
                    "fecha_limite_adecuacion": { "type": "STRING", "nullable": true },
                    "departamentos_impactados": {
                        "type": "ARRAY",
                        "items": {
                            "type": "OBJECT",
                            "properties": {
                                "departamento_id": { "type": "STRING" },
                                "motivo": { "type": "STRING" }
                            },
                            "required": ["departamento_id", "motivo"]
                        }
                    }
                },
                "required": [
                    "resumen_ejecutivo",
                    "aplica_a_aap",
                    "justificacion_aplicabilidad",
                    "departamentos_impactados"
                ]
            }
        }
    });

    let mut espera = 4.0_f64;
    let mut ultimo_error = String::from("Sin respuesta del servicio GenAI");

    for intento in 1..=3 {
        let respuesta = client.post(&url).json(&payload).send();

        match respuesta {
            Ok(res) if res.status().is_success() => {
                let gemini_res: GeminiResponse = res.json()?;
                let json_texto = gemini_res
                    .candidates
                    .first()
                    .and_then(|c| c.content.parts.first())
                    .map(|p| p.text.as_str())
                    .ok_or("Respuesta vacía desde Gemini")?;

                let analisis: AnalisisNormativo = serde_json::from_str(json_texto)?;
                return Ok(analisis);
            }
            Ok(res) => {
                let status = res.status();
                let detalle: String = res.text().unwrap_or_default().chars().take(220).collect();
                ultimo_error = format!("HTTP {status}: {detalle}");
                println!("[!] Gemini {ultimo_error} (intento {intento}/3)");
            }
            Err(e) => {
                ultimo_error = format!("Error de red: {e}");
                println!("[!] Gemini {ultimo_error} (intento {intento}/3)");
            }
        }

        if intento < 3 {
            thread::sleep(Duration::from_secs_f64(espera));
            espera *= 2.0;
        }
    }

    Err(format!("Fallo GenAI tras 3 intentos ({ultimo_error})").into())
}

/// Recuperador local de contingencia cuando falla la conexión o cuota con GenAI.
/// Construye un resumen extractivo directo del PDF y evalúa aplicabilidad, plazos y áreas por reglas de dominio.
pub fn generar_analisis_contingencia(
    tipo_documento: &str,
    asunto: &str,
    texto_norma: &str,
) -> AnalisisNormativo {
    let resumen_ejecutivo = extraer_resumen_local(tipo_documento, asunto, texto_norma);
    let (aplica_a_aap, justificacion_aplicabilidad) =
        evaluar_aplicabilidad_local(asunto, texto_norma);
    let (plazo_adecuacion_dias, fecha_limite_adecuacion) = extraer_plazos_locales(texto_norma);
    let departamentos_impactados =
        detectar_departamentos_locales(aplica_a_aap, asunto, texto_norma);

    AnalisisNormativo {
        resumen_ejecutivo,
        aplica_a_aap,
        justificacion_aplicabilidad,
        plazo_adecuacion_dias,
        fecha_limite_adecuacion,
        departamentos_impactados,
    }
}

fn extraer_resumen_local(tipo_documento: &str, asunto: &str, texto_norma: &str) -> String {
    let parrafos_utiles: Vec<&str> = texto_norma
        .split("\n\n")
        .flat_map(|bloque| bloque.lines())
        .map(str::trim)
        .filter(|linea| {
            let chars = linea.chars().count();
            if chars < 65 {
                return false;
            }
            let upper = linea.to_uppercase();
            !upper.starts_with("SUPERINTENDENCIA DE BANCOS")
                && !upper.starts_with("PÁGINA ")
                && !upper.starts_with("PAGINA ")
                && !upper.contains("[REQUIERE OCR")
        })
        .collect();

    if parrafos_utiles.is_empty() {
        return format!(
            "[Resumen de contingencia local] Disposición de tipo {tipo_documento} emitida por la Superintendencia de Bancos: \"{asunto}\". \
             Se recomienda revisión directa del PDF adjunto mientras se restablece el servicio GenAI."
        );
    }

    let claves_alta_senal = [
        "tiene por objeto",
        "objeto establecer",
        "pone en consulta",
        "tiene a bien",
        "dispone",
        "resuelve",
        "instruye",
        "deberán",
        "alcance",
        "lineamientos",
        "modificar",
    ];

    let mut seleccionados: Vec<&str> = Vec::with_capacity(3);

    for p in &parrafos_utiles {
        let low = p.to_lowercase();
        if claves_alta_senal.iter().any(|k| low.contains(k)) && seleccionados.len() < 2 {
            seleccionados.push(*p);
        }
    }

    for p in &parrafos_utiles {
        if seleccionados.len() >= 2 {
            break;
        }
        if !seleccionados.contains(p) {
            seleccionados.push(*p);
        }
    }

    let extracto_unido = seleccionados.join("\n\n");
    let extracto_recortado = recortar_en_frase(&extracto_unido, 780);

    format!("{asunto}.\n\nExtracto clave del documento:\n{extracto_recortado}")
}

fn recortar_en_frase(texto: &str, max_chars: usize) -> String {
    if texto.chars().count() <= max_chars {
        return texto.to_string();
    }

    let ventana: String = texto.chars().take(max_chars).collect();
    if let Some(pos_punto) = ventana.rfind(". ") {
        if pos_punto > max_chars / 2 {
            return format!("{}.", &ventana[..pos_punto]);
        }
    }
    if let Some(pos_espacio) = ventana.rfind(' ') {
        return format!("{}...", &ventana[..pos_espacio]);
    }
    format!("{ventana}...")
}

fn evaluar_aplicabilidad_local(asunto: &str, texto_norma: &str) -> (bool, String) {
    let muestra: String = texto_norma.chars().take(18_000).collect();
    let corpus = format!("{asunto} {muestra}").to_lowercase();

    let menciones_aap = [
        "asociaciones de ahorros y préstamos",
        "asociaciones de ahorros y prestamos",
        "asociación de ahorros y préstamos",
        "aa&p",
        "entidades de intermediación financiera",
        "entidades de intermediacion financiera",
        "todas las entidades",
        "sistema financiero nacional",
    ];

    let menciones_exclusivas_otras = [
        "agentes de cambio",
        "agentes de remesas y cambio",
        "corporaciones de crédito",
        "corporaciones de credito",
        "sociedades fiduciarias",
    ];

    let menciona_aap_o_eif = menciones_aap.iter().any(|t| corpus.contains(t));
    let menciona_solo_otras =
        !menciona_aap_o_eif && menciones_exclusivas_otras.iter().any(|t| corpus.contains(t));

    if menciona_aap_o_eif {
        (
            true,
            "[Modo Contingencia Local - Sin conexión a GenAI] Se identificaron referencias expresas a Entidades de Intermediación Financiera (EIF) o Asociaciones de Ahorros y Préstamos (AA&P) en el texto normativo. Esta norma quedó agendada para re-análisis automático con IA cuando se restablezca la conexión.".to_string(),
        )
    } else if menciona_solo_otras {
        (
            false,
            "[Modo Contingencia Local - Sin conexión a GenAI] El alcance preliminar menciona subsectores específicos distintos a AA&P sin referencias explícitas a EIF generales. Queda agendada para verificación automática con GenAI.".to_string(),
        )
    } else {
        (
            true,
            "[Modo Contingencia Local - Sin conexión a GenAI] Por criterio prudencial de cumplimiento se marca para revisión preventiva mientras el recuperador automático reintenta el análisis profundo con GenAI.".to_string(),
        )
    }
}

fn extraer_plazos_locales(texto_norma: &str) -> (Option<i32>, Option<String>) {
    let muestra: String = texto_norma.chars().take(25_000).collect();

    let re_plazo_contexto = Regex::new(
        r"(?i)(?:plazo(?:\s+m[áa]ximo)?(?:\s+de\s+adecuaci[óo]n)?\s+de|dentro\s+de(?:\s+los)?|t[ée]rmino\s+de)\s+(\d{1,3})\s+d[íi]as",
    )
    .ok();

    let re_dias_generico =
        Regex::new(r"(?i)\b(\d{1,3})\s+d[íi]as\s+(?:calendario|h[áa]biles|laborables)\b").ok();

    let dias = re_plazo_contexto
        .and_then(|re| re.captures(&muestra))
        .and_then(|cap| cap.get(1))
        .and_then(|m| m.as_str().parse::<i32>().ok())
        .or_else(|| {
            re_dias_generico
                .and_then(|re| re.captures(&muestra))
                .and_then(|cap| cap.get(1))
                .and_then(|m| m.as_str().parse::<i32>().ok())
        });

    let re_fecha_limite = Regex::new(
        r"(?i)(?:hasta\s+el|a\s+m[áa]s\s+tardar\s+el|fecha\s+l[íi]mite[:\s]+)\s*(\d{1,2}\s+de\s+[a-záéíóú]+\s+de(?:l)?\s+\d{4}|\d{2}/\d{2}/\d{4})",
    )
    .ok();

    let fecha_limite = re_fecha_limite
        .and_then(|re| re.captures(&muestra))
        .and_then(|cap| cap.get(1))
        .map(|m| m.as_str().trim().to_string());

    (dias, fecha_limite)
}

fn detectar_departamentos_locales(
    aplica_a_aap: bool,
    asunto: &str,
    texto_norma: &str,
) -> Vec<DepartamentoImpactado> {
    if !aplica_a_aap {
        return Vec::new();
    }

    let muestra: String = texto_norma.chars().take(20_000).collect();
    let corpus = format!("{asunto} {muestra}").to_lowercase();

    let reglas: &[(&str, &[&str], &str)] = &[
        (
            "Cumplimiento y Prevención LAFT",
            &[
                "lavado de activos",
                "debida diligencia",
                "sujeto obligado",
                "cumplimiento",
                "financiamiento del terrorismo",
                "uaf",
            ],
            "Revisión de obligaciones regulatorias, políticas internas y controles de cumplimiento.",
        ),
        (
            "Gestión Integral de Riesgos",
            &[
                "riesgo crediticio",
                "liquidez",
                "solvencia",
                "provisiones",
                "evaluación de activos",
                "riesgo operacional",
                "tasa de interés",
            ],
            "Evaluación de impacto en modelos, límites prudenciales o metodologías de riesgo.",
        ),
        (
            "Tecnología y Seguridad (TI)",
            &[
                "ciberseguridad",
                "seguridad de la información",
                "tecnológico",
                "sistemas",
                "interoperabilidad",
                "subcontratación",
                "nube",
                "api",
            ],
            "Verificación de requerimientos técnicos, arquitectura de sistemas o controles de ciberseguridad.",
        ),
        (
            "Operaciones y Contabilidad",
            &[
                "manual de contabilidad",
                "estados financieros",
                "encaje legal",
                "remisión de información",
                "banconomía",
                "comisiones",
                "tarifario",
            ],
            "Adecuación de reportes regulatorios, registros contables o procesos operativos.",
        ),
        (
            "Negocios y Crédito",
            &[
                "cartera de créditos",
                "préstamos",
                "hipotecario",
                "cuentas de ahorro",
                "tarjetas",
                "deudores",
            ],
            "Ajuste potencial en originación, productos activos/pasivos o condiciones comerciales.",
        ),
        (
            "Legal y Protección al Usuario",
            &[
                "gobierno corporativo",
                "estatutos",
                "contratos de adhesión",
                "protección al usuario",
                "prousuario",
                "reclamaciones",
            ],
            "Revisión jurídica de contratos, gobierno corporativo o lineamientos de atención al usuario.",
        ),
    ];

    let mut impactados = Vec::new();
    for (depto, palabras, motivo) in reglas {
        if palabras.iter().any(|p| corpus.contains(p)) {
            impactados.push(DepartamentoImpactado {
                departamento_id: (*depto).to_string(),
                motivo: (*motivo).to_string(),
            });
        }
    }

    if impactados.is_empty() {
        impactados.push(DepartamentoImpactado {
            departamento_id: "Cumplimiento Regulatorio".to_string(),
            motivo: "Evaluación inicial preventiva de alcance normativo (generada en modo contingencia local).".to_string(),
        });
    }

    impactados
}
