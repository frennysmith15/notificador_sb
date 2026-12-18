use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::env;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaDirigida {
    pub area: String,
    pub enfoque: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalisisNormativo {
    pub aplica_a_aap: bool,
    pub introduccion: String,
    pub areas_dirigidas: Vec<AreaDirigida>,
    pub novedades_exigencias: Vec<String>,
    pub reiteraciones_modificaciones: Vec<String>,
    pub informaciones_gobernanza_plazos: String,
    pub plazo_adecuacion_dias: Option<i32>,
    pub fecha_limite_adecuacion: Option<String>,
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
        "Eres un especialista senior de cumplimiento regulatorio en República Dominicana.\n\
         Analiza la siguiente disposición de la Superintendencia de Bancos (SB) desde la perspectiva de una Asociación de Ahorros y Préstamos (AA&P).\n\
         En lugar de enfocar el análisis en una evaluación de impacto, estructúralo estrictamente en estos cinco ejes claros y accionables:\n\
         1. introduccion: Contexto general de la disposición, propósito u objeto principal, alcance y si resulta aplicable a las AA&P (explicando brevemente la razón).\n\
         2. areas_dirigidas: Áreas o unidades internas a las que se dirige la norma, indicando el nombre del área (`area`) y el rol, materia o responsabilidad específica que le corresponde atender (`enfoque`).\n\
         3. novedades_exigencias: Lista puntual de los nuevos lineamientos, requisitos, obligaciones, controles o exigencias que introduce la disposición.\n\
         4. reiteraciones_modificaciones: Lista puntual de disposiciones, circulares, instructivos o criterios previos que se reiteran, modifican, actualizan o derogan (si es una disposición totalmente nueva sin cambios a normas previas, indícalo claramente).\n\
         5. informaciones_gobernanza_plazos: Informaciones relevantes adicionales, responsabilidades de gobernanza (Consejo de Directores, comités, alta gerencia, aprobaciones o reportes), entrada en vigencia, fechas clave y plazos de adecuación o remisión.\n\n\
         Adicionalmente completa los campos estructurados `aplica_a_aap` (booleano), `plazo_adecuacion_dias` (entero o null) y `fecha_limite_adecuacion` (texto o null).\n\n\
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
                    "aplica_a_aap": { "type": "BOOLEAN" },
                    "introduccion": { "type": "STRING" },
                    "areas_dirigidas": {
                        "type": "ARRAY",
                        "items": {
                            "type": "OBJECT",
                            "properties": {
                                "area": { "type": "STRING" },
                                "enfoque": { "type": "STRING" }
                            },
                            "required": ["area", "enfoque"]
                        }
                    },
                    "novedades_exigencias": {
                        "type": "ARRAY",
                        "items": { "type": "STRING" }
                    },
                    "reiteraciones_modificaciones": {
                        "type": "ARRAY",
                        "items": { "type": "STRING" }
                    },
                    "informaciones_gobernanza_plazos": { "type": "STRING" },
                    "plazo_adecuacion_dias": { "type": "INTEGER", "nullable": true },
                    "fecha_limite_adecuacion": { "type": "STRING", "nullable": true }
                },
                "required": [
                    "aplica_a_aap",
                    "introduccion",
                    "areas_dirigidas",
                    "novedades_exigencias",
                    "reiteraciones_modificaciones",
                    "informaciones_gobernanza_plazos"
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
/// Construye un análisis extractivo directo del PDF orientado a los cinco ejes normativos.
pub fn generar_analisis_contingencia(
    tipo_documento: &str,
    asunto: &str,
    texto_norma: &str,
) -> AnalisisNormativo {
    let resumen_base = extraer_resumen_local(tipo_documento, asunto, texto_norma);
    let (aplica_a_aap, nota_aplicabilidad) = evaluar_aplicabilidad_local(asunto, texto_norma);
    let introduccion = format!("{resumen_base}\n\n{nota_aplicabilidad}");

    let (plazo_adecuacion_dias, fecha_limite_adecuacion) = extraer_plazos_locales(texto_norma);
    let areas_dirigidas = detectar_areas_dirigidas_locales(aplica_a_aap, asunto, texto_norma);
    let novedades_exigencias = extraer_novedades_exigencias_locales(texto_norma);
    let reiteraciones_modificaciones = extraer_reiteraciones_modificaciones_locales(texto_norma);
    let informaciones_gobernanza_plazos = extraer_gobernanza_plazos_locales(
        texto_norma,
        plazo_adecuacion_dias,
        fecha_limite_adecuacion.as_deref(),
    );

    AnalisisNormativo {
        aplica_a_aap,
        introduccion,
        areas_dirigidas,
        novedades_exigencias,
        reiteraciones_modificaciones,
        informaciones_gobernanza_plazos,
        plazo_adecuacion_dias,
        fecha_limite_adecuacion,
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
    let menciona_solo_otras = !menciona_aap_o_eif
        && menciones_exclusivas_otras
            .iter()
            .any(|t| corpus.contains(t));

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

fn detectar_areas_dirigidas_locales(
    aplica_a_aap: bool,
    asunto: &str,
    texto_norma: &str,
) -> Vec<AreaDirigida> {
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
            "Seguimiento de obligaciones regulatorias, políticas internas y controles de cumplimiento.",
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
            "Alineación de modelos, límites prudenciales, metodologías y reportes de gestión de riesgos.",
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
            "Atención a requerimientos técnicos, arquitectura de sistemas y controles de seguridad de la información.",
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
            "Preparación y remisión de reportes regulatorios, registros contables y procesos operativos.",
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
            "Aplicación de lineamientos en originación, productos activos/pasivos y condiciones comerciales.",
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
            "Revisión jurídica de contratos, gobierno corporativo y lineamientos de atención al usuario.",
        ),
    ];

    let mut areas = Vec::new();
    for (area, palabras, enfoque) in reglas {
        if palabras.iter().any(|p| corpus.contains(p)) {
            areas.push(AreaDirigida {
                area: (*area).to_string(),
                enfoque: (*enfoque).to_string(),
            });
        }
    }

    if areas.is_empty() {
        areas.push(AreaDirigida {
            area: "Cumplimiento Regulatorio".to_string(),
            enfoque: "Evaluación inicial de alcance y direccionamiento interno (generada en modo contingencia local).".to_string(),
        });
    }

    areas
}

fn extraer_lineas_por_claves(
    texto_norma: &str,
    claves: &[&str],
    max_items: usize,
) -> Vec<String> {
    let muestra: String = texto_norma.chars().take(28_000).collect();
    let mut resultados = Vec::with_capacity(max_items);

    for linea in muestra.split("\n\n").flat_map(|b| b.lines()).map(str::trim) {
        if resultados.len() >= max_items {
            break;
        }
        let chars = linea.chars().count();
        if chars < 55 {
            continue;
        }
        let upper = linea.to_uppercase();
        if upper.starts_with("SUPERINTENDENCIA DE BANCOS")
            || upper.starts_with("PÁGINA ")
            || upper.starts_with("PAGINA ")
            || upper.contains("[REQUIERE OCR")
        {
            continue;
        }

        let low = linea.to_lowercase();
        if claves.iter().any(|k| low.contains(k)) {
            let texto_limpio = recortar_en_frase(linea, 320);
            if !resultados.contains(&texto_limpio) {
                resultados.push(texto_limpio);
            }
        }
    }

    resultados
}

fn extraer_novedades_exigencias_locales(texto_norma: &str) -> Vec<String> {
    let claves = [
        "deberán",
        "deberan",
        "se establece",
        "establecer",
        "exige",
        "obligación",
        "obligacion",
        "requerimiento",
        "lineamientos",
        "remitir",
        "implementar",
        "dispone",
    ];

    let hallazgos = extraer_lineas_por_claves(texto_norma, &claves, 3);
    if hallazgos.is_empty() {
        vec![
            "[Modo Contingencia Local] No se extrajeron exigencias específicas automáticamente; revisar el PDF adjunto mientras se completa el análisis con GenAI."
                .to_string(),
        ]
    } else {
        hallazgos
    }
}

fn extraer_reiteraciones_modificaciones_locales(texto_norma: &str) -> Vec<String> {
    let claves = [
        "modifica",
        "modificación",
        "modificacion",
        "deroga",
        "sustituye",
        "reitera",
        "enmienda",
        "deja sin efecto",
        "actualiza",
        "se mantiene",
        "continúa vigente",
        "continua vigente",
    ];

    let hallazgos = extraer_lineas_por_claves(texto_norma, &claves, 3);
    if hallazgos.is_empty() {
        vec![
            "[Modo Contingencia Local] No se identificaron reiteraciones ni modificaciones expresas en la extracción preliminar."
                .to_string(),
        ]
    } else {
        hallazgos
    }
}

fn extraer_gobernanza_plazos_locales(
    texto_norma: &str,
    plazo_dias: Option<i32>,
    fecha_limite: Option<&str>,
) -> String {
    let claves_gobernanza = [
        "consejo de directores",
        "comité",
        "comite",
        "alta gerencia",
        "aprobación",
        "aprobacion",
        "vigencia",
        "entrada en vigor",
        "entrará en vigencia",
        "entrara en vigencia",
        "incumplimiento",
        "sanción",
        "sancion",
    ];

    let hallazgos = extraer_lineas_por_claves(texto_norma, &claves_gobernanza, 2);
    let resumen_plazo = match (plazo_dias, fecha_limite) {
        (Some(dias), Some(fecha)) => {
            format!("Plazo identificado: {dias} días (fecha límite estimada: {fecha}).")
        }
        (Some(dias), None) => format!("Plazo identificado: {dias} días."),
        (None, Some(fecha)) => format!("Fecha límite identificada: {fecha}."),
        (None, None) => {
            "No se identificó un plazo numérico o fecha límite específica en la extracción local."
                .to_string()
        }
    };

    if hallazgos.is_empty() {
        format!(
            "[Modo Contingencia Local] {resumen_plazo} Se recomienda validar en el documento adjunto las responsabilidades de gobernanza, vigencia y posibles reportes al Consejo o comités."
        )
    } else {
        format!(
            "{}\n\n{resumen_plazo}",
            hallazgos.join("\n\n")
        )
    }
}
