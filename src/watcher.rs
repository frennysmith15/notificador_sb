use crate::analisis::{
    AnalisisNormativo, analizar_norma_con_reintentos, generar_analisis_contingencia,
};
use crate::db::{BaseDatos, ClasificacionRegistro, NormaRegistro};
use crate::sanitizer::{determine_hierarchy, sanitize_codigo, sanitize_fecha, sanitize_texto};
use rand::Rng;
use regex::Regex;
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use scraper::{ElementRef, Html, Selector};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;
use url::Url;

const BASE_DOMAIN: &str = "https://sb.gob.do";

fn crear_cliente_http() -> Result<Client, reqwest::Error> {
    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
        ),
    );

    Client::builder()
        .default_headers(headers)
        .timeout(Duration::from_secs(30))
        .build()
}

fn safe_http_get(
    db: &BaseDatos,
    client: &Client,
    url: &str,
    codigo_norma: Option<&str>,
    max_retries: u32,
) -> Option<Response> {
    let mut wait_secs = 6.0_f64;

    for attempt in 1..=max_retries {
        match client.get(url).send() {
            Ok(res) => {
                let status = res.status().as_u16();
                if status == 200 {
                    return Some(res);
                } else if [429, 403, 503].contains(&status) {
                    db.registrar_bitacora(
                        "WARN",
                        "HTTP_SB",
                        codigo_norma,
                        &format!(
                            "HTTP {status} en {url} (intento {attempt}/{max_retries}). Esperando {wait_secs:.1}s..."
                        ),
                    );
                    thread::sleep(Duration::from_secs_f64(wait_secs));
                    wait_secs *= 2.0;
                } else {
                    db.registrar_bitacora(
                        "ERROR",
                        "HTTP_SB",
                        codigo_norma,
                        &format!("HTTP {status} inesperado al consultar {url}"),
                    );
                    return None;
                }
            }
            Err(e) => {
                db.registrar_bitacora(
                    "WARN",
                    "HTTP_SB",
                    codigo_norma,
                    &format!("Error de conexión (intento {attempt}/{max_retries}) en {url}: {e}"),
                );
                thread::sleep(Duration::from_secs(3));
            }
        }
    }
    None
}

fn extraer_texto_selector(parent: ElementRef, selector: &Selector) -> String {
    parent
        .select(selector)
        .next()
        .map(|el| el.text().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn extract_pdf_text_in_memory(pdf_bytes: &[u8]) -> String {
    match pdf_extract::extract_text_from_mem(pdf_bytes) {
        Ok(raw_text) => sanitize_texto(&raw_text),
        Err(_) => String::new(),
    }
}

fn guardar_clasificacion_db(
    db: &BaseDatos,
    documento_id: i64,
    analisis: &AnalisisNormativo,
    es_contingencia: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let areas_dirigidas_json = serde_json::to_string(&analisis.areas_dirigidas)?;
    let novedades_exigencias_json = serde_json::to_string(&analisis.novedades_exigencias)?;
    let reiteraciones_modificaciones_json =
        serde_json::to_string(&analisis.reiteraciones_modificaciones)?;
    let clasificacion = ClasificacionRegistro {
        documento_id,
        aplica_a_aap: analisis.aplica_a_aap,
        introduccion: analisis.introduccion.clone(),
        areas_dirigidas_json,
        novedades_exigencias_json,
        reiteraciones_modificaciones_json,
        informaciones_gobernanza_plazos: analisis.informaciones_gobernanza_plazos.clone(),
        plazo_dias: analisis.plazo_adecuacion_dias,
        fecha_limite: analisis.fecha_limite_adecuacion.clone(),
        es_contingencia,
    };
    db.guardar_clasificacion(&clasificacion)?;
    Ok(())
}

fn despachar_notificacion_outlook(
    db: &BaseDatos,
    codigo: &str,
    tipo_documento: &str,
    nivel_jerarquico: i32,
    fecha_emision: &str,
    estatus: &str,
    asunto: &str,
    ruta_pdf: &Path,
    analisis: &AnalisisNormativo,
    etiqueta_modo: Option<&str>,
) {
    let destinatarios = std::env::var("DESTINATARIOS_CORREO")
        .unwrap_or_else(|_| "fdelacruz@adap.com.do".to_string());

    let adjunto_disponible = if ruta_pdf.is_file() {
        Some(ruta_pdf)
    } else {
        db.registrar_bitacora(
            "WARN",
            "OUTLOOK",
            Some(codigo),
            &format!(
                "No se encontró el PDF local ({}) para adjuntar; se despachará el correo sin adjunto.",
                ruta_pdf.display()
            ),
        );
        None
    };

    let nombre_adjunto = adjunto_disponible
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());

    let datos_correo = crate::outlook::DatosCorreoNorma {
        codigo,
        tipo_documento,
        nivel_jerarquico,
        fecha_emision,
        estatus,
        asunto,
        analisis,
        nombre_adjunto,
    };

    let html_correo = crate::outlook::generar_html_ejecutivo(&datos_correo);
    let sufijo_aplica = if analisis.aplica_a_aap {
        "Aplica a AA&P"
    } else {
        "Informativa"
    };

    let asunto_correo = match etiqueta_modo {
        Some(modo) => format!("[Normativa SB | {modo}] {codigo} - {sufijo_aplica}"),
        None => format!("[Normativa SB] {codigo} - {sufijo_aplica}"),
    };

    // Leemos ENV la variable OUTLOOK_SOLO_MOSTRAR
    let solo_mostrar = std::env::var("OUTLOOK_SOLO_MOSTRAR").is_ok_and(|v| {
        let valor = v.trim();
        valor.eq_ignore_ascii_case("true") || valor == "1"
    });
    match crate::outlook::enviar_correo_outlook(
        &destinatarios,
        &asunto_correo,
        &html_correo,
        adjunto_disponible,
        solo_mostrar,
    ) {
        Ok(_) => db.registrar_bitacora(
            "INFO",
            "OUTLOOK",
            Some(codigo),
            &format!(
                "Notificación preparada/enviada en Outlook hacia '{destinatarios}' (adjunto={})",
                nombre_adjunto.unwrap_or("ninguno")
            ),
        ),
        Err(e) => db.registrar_bitacora(
            "ERROR",
            "OUTLOOK",
            Some(codigo),
            &format!("Error despachando correo por Outlook COM: {e}"),
        ),
    }
}

/// Intenta recuperar con GenAI las normas que en corridas anteriores quedaron sin resumen
/// o con resumen local de contingencia por caída de conexión.
fn ejecutar_recuperador_genai(db: &BaseDatos, client: &Client) -> usize {
    let pendientes = match db.obtener_normas_pendientes_genai() {
        Ok(lista) => lista,
        Err(e) => {
            db.registrar_bitacora(
                "ERROR",
                "RECUPERADOR",
                None,
                &format!("No se pudo consultar la cola de normas pendientes de GenAI: {e}"),
            );
            return 0;
        }
    };

    if pendientes.is_empty() {
        return 0;
    }

    db.registrar_bitacora(
        "INFO",
        "RECUPERADOR",
        None,
        &format!(
            "Se detectaron {} norma(s) pendientes de resumen GenAI. Iniciando recuperación...",
            pendientes.len()
        ),
    );

    let mut recuperadas = 0usize;

    for item in pendientes {
        match analizar_norma_con_reintentos(
            client,
            &item.codigo_oficial,
            &item.titulo_asunto,
            &item.contenido_texto,
        ) {
            Ok(analisis) => {
                if let Err(e) = guardar_clasificacion_db(db, item.id, &analisis, false) {
                    db.registrar_bitacora(
                        "ERROR",
                        "DB",
                        Some(&item.codigo_oficial),
                        &format!("Error guardando resumen GenAI recuperado: {e}"),
                    );
                    continue;
                }

                recuperadas += 1;
                db.registrar_bitacora(
                    "INFO",
                    "RECUPERADOR",
                    Some(&item.codigo_oficial),
                    &format!(
                        "Resumen IA recuperado exitosamente (aplica_a_aap={}, areas={}, novedades={}, modificaciones={})",
                        analisis.aplica_a_aap,
                        analisis.areas_dirigidas.len(),
                        analisis.novedades_exigencias.len(),
                        analisis.reiteraciones_modificaciones.len()
                    ),
                );

                despachar_notificacion_outlook(
                    db,
                    &item.codigo_oficial,
                    &item.tipo_documento,
                    item.nivel_jerarquico,
                    &item.fecha_emision,
                    &item.estatus,
                    &item.titulo_asunto,
                    Path::new(&item.archivo_ruta),
                    &analisis,
                    Some("Resumen IA Recuperado"),
                );
            }
            Err(err_genai) => {
                if !item.tiene_contingencia_previa {
                    // Norma histórica que había quedado huérfana sin ninguna clasificación: generamos contingencia ahora.
                    let contingencia = generar_analisis_contingencia(
                        &item.tipo_documento,
                        &item.titulo_asunto,
                        &item.contenido_texto,
                    );

                    if let Err(e) = guardar_clasificacion_db(db, item.id, &contingencia, true) {
                        db.registrar_bitacora(
                            "ERROR",
                            "DB",
                            Some(&item.codigo_oficial),
                            &format!("Error guardando contingencia para norma pendiente: {e}"),
                        );
                        continue;
                    }

                    db.registrar_bitacora(
                        "WARN",
                        "RECUPERADOR",
                        Some(&item.codigo_oficial),
                        &format!(
                            "GenAI continúa sin conexión ({err_genai}). Se generó resumen de contingencia local."
                        ),
                    );

                    despachar_notificacion_outlook(
                        db,
                        &item.codigo_oficial,
                        &item.tipo_documento,
                        item.nivel_jerarquico,
                        &item.fecha_emision,
                        &item.estatus,
                        &item.titulo_asunto,
                        Path::new(&item.archivo_ruta),
                        &contingencia,
                        Some("Contingencia Local"),
                    );
                } else {
                    db.registrar_bitacora(
                        "WARN",
                        "RECUPERADOR",
                        Some(&item.codigo_oficial),
                        &format!(
                            "GenAI aún no disponible ({err_genai}). Se mantiene resumen de contingencia hasta el próximo ciclo."
                        ),
                    );
                }
            }
        }
    }

    recuperadas
}

pub fn ejecutar_watcher(db: &BaseDatos, pdf_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("==================================================================");
    println!("[*] INICIANDO WATCHER DIFERENCIAL (SUPERINTENDENCIA DE BANCOS)");
    println!("==================================================================");

    fs::create_dir_all(pdf_dir)?;

    let max_normas: usize = std::env::var("MAX_NORMAS_PROCESAR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);

    let mut codigos_registrados = db.obtener_codigos_registrados()?;
    db.registrar_bitacora(
        "INFO",
        "WATCHER",
        None,
        &format!(
            "Inicio de ciclo. Normas registradas en SQLite: {} | Lote de revisión: {}",
            codigos_registrados.len(),
            max_normas
        ),
    );

    let client = crear_cliente_http()?;

    // Fase 1: Intentar recuperar resúmenes pendientes de corridas previas donde falló GenAI
    let recuperadas_genai = ejecutar_recuperador_genai(db, &client);

    // Fase 2: Consultar catálogo reciente de la Superintendencia de Bancos
    let catalog_url = format!(
        "https://sb.gob.do/regulacion/normativas-sb/?size={}",
        max_normas
    );

    let res = match safe_http_get(db, &client, &catalog_url, None, 3) {
        Some(r) => r,
        None => {
            db.registrar_bitacora(
                "ERROR",
                "HTTP_SB",
                None,
                "No fue posible acceder al catálogo del portal de la Superintendencia de Bancos.",
            );
            return Ok(());
        }
    };

    let html_body = res.text()?;
    let document = Html::parse_document(&html_body);

    let card_sel = Selector::parse("div.document_card").unwrap();
    let title_sel = Selector::parse("div.title_container").unwrap();
    let label_sel = Selector::parse("div.label").unwrap();
    let date_sel = Selector::parse("div.date").unwrap();
    let desc_sel = Selector::parse("div.description_container").unwrap();
    let status_sel = Selector::parse("div.value").unwrap();
    let link_sel = Selector::parse("a[href]").unwrap();

    let cards: Vec<ElementRef> = document.select(&card_sel).take(max_normas).collect();
    db.registrar_bitacora(
        "INFO",
        "HTTP_SB",
        None,
        &format!(
            "Catálogo SB consultado correctamente ({} tarjeta(s) inspeccionada(s)).",
            cards.len()
        ),
    );

    let base_url = Url::parse(BASE_DOMAIN)?;
    let re_filename = Regex::new(r"[^A-Za-z0-9_-]").unwrap();
    let mut rng = rand::thread_rng();
    let mut novedades_procesadas = 0usize;

    for card in cards {
        let raw_code = extraer_texto_selector(card, &title_sel);
        let codigo = sanitize_codigo(&raw_code);

        if codigo.is_empty() || codigos_registrados.contains(&codigo) {
            continue;
        }

        novedades_procesadas += 1;
        db.registrar_bitacora(
            "INFO",
            "WATCHER",
            Some(&codigo),
            "Nueva disposición normativa detectada en el portal SB.",
        );

        let raw_tipo = extraer_texto_selector(card, &label_sel);
        let tipo = if raw_tipo.trim().is_empty() {
            "Circular".to_string()
        } else {
            sanitize_texto(&raw_tipo)
        };

        let raw_fecha = extraer_texto_selector(card, &date_sel);
        let fecha = sanitize_fecha(&raw_fecha);

        let raw_asunto = extraer_texto_selector(card, &desc_sel);
        let asunto = if raw_asunto.trim().is_empty() {
            "Sin asunto especificado".to_string()
        } else {
            sanitize_texto(&raw_asunto)
        };

        let raw_estatus = extraer_texto_selector(card, &status_sel);
        let estatus = if raw_estatus.trim().is_empty() {
            "VIGENTE".to_string()
        } else {
            raw_estatus.trim().to_uppercase()
        };

        let nivel = determine_hierarchy(&tipo, &codigo);

        let href_detalle = match card
            .select(&link_sel)
            .next()
            .and_then(|a| a.value().attr("href"))
        {
            Some(h) => h,
            None => {
                db.registrar_bitacora(
                    "WARN",
                    "HTTP_SB",
                    Some(&codigo),
                    "Tarjeta omitida porque no contiene enlace de detalle.",
                );
                continue;
            }
        };

        let detail_url = base_url.join(href_detalle)?;
        thread::sleep(Duration::from_secs_f64(rng.gen_range(1.5..3.0)));

        let detail_res = match safe_http_get(db, &client, detail_url.as_str(), Some(&codigo), 3) {
            Some(r) => r,
            None => {
                db.registrar_bitacora(
                    "ERROR",
                    "HTTP_SB",
                    Some(&codigo),
                    &format!("No se pudo cargar la página de detalle ({detail_url})."),
                );
                continue;
            }
        };

        let detail_html = detail_res.text()?;
        let detail_doc = Html::parse_document(&detail_html);

        let pdf_href = detail_doc
            .select(&link_sel)
            .filter_map(|a| a.value().attr("href"))
            .find(|href| href.to_lowercase().contains(".pdf"));

        let pdf_href = match pdf_href {
            Some(h) => h,
            None => {
                db.registrar_bitacora(
                    "WARN",
                    "PDF",
                    Some(&codigo),
                    &format!("No se encontró enlace a archivo PDF dentro de {detail_url}."),
                );
                continue;
            }
        };

        let pdf_url = base_url.join(pdf_href)?;
        let clean_filename = format!("{}.pdf", re_filename.replace_all(&codigo, "_"));
        let local_path = pdf_dir.join(&clean_filename);

        thread::sleep(Duration::from_secs_f64(rng.gen_range(1.0..2.5)));

        let pdf_res = match safe_http_get(db, &client, pdf_url.as_str(), Some(&codigo), 3) {
            Some(r) => r,
            None => {
                db.registrar_bitacora(
                    "ERROR",
                    "PDF",
                    Some(&codigo),
                    &format!("Falló la descarga del binario PDF desde {pdf_url}."),
                );
                continue;
            }
        };

        let pdf_bytes = pdf_res.bytes()?;
        fs::write(&local_path, &pdf_bytes)?;

        let mut texto_norma = extract_pdf_text_in_memory(&pdf_bytes);
        let requiere_ocr = texto_norma.len() < 50;
        if requiere_ocr {
            texto_norma = "[REQUIERE OCR - HISTÓRICO O ESCANEADO]".to_string();
            db.registrar_bitacora(
                "WARN",
                "PDF",
                Some(&codigo),
                &format!("PDF descargado ({clean_filename}), pero sin capa de texto legible (requiere OCR)."),
            );
        } else {
            db.registrar_bitacora(
                "INFO",
                "PDF",
                Some(&codigo),
                &format!(
                    "PDF descargado ({clean_filename}) y texto extraído ({} caracteres).",
                    texto_norma.len()
                ),
            );
        }

        let registro = NormaRegistro {
            codigo_oficial: codigo.clone(),
            tipo_documento: tipo,
            nivel_jerarquico: nivel,
            titulo_asunto: asunto,
            fecha_emision: fecha,
            estatus,
            archivo_ruta: local_path.display().to_string(),
            contenido_texto: texto_norma,
        };

        db.insertar_o_actualizar(&registro)?;
        codigos_registrados.insert(codigo.clone());
        db.registrar_bitacora(
            "INFO",
            "DB",
            Some(&codigo),
            "Norma registrada en documentos_normativos.",
        );

        thread::sleep(Duration::from_secs_f64(rng.gen_range(3.0..5.0)));

        let doc_id = db.obtener_id_por_codigo(&codigo)?;

        if registro.contenido_texto.len() >= 100 {
            db.registrar_bitacora(
                "INFO",
                "GENAI",
                Some(&codigo),
                "Analizando disposición normativa para AA&P con Gemini...",
            );

            match analizar_norma_con_reintentos(
                &client,
                &codigo,
                &registro.titulo_asunto,
                &registro.contenido_texto,
            ) {
                Ok(analisis) => {
                    guardar_clasificacion_db(db, doc_id, &analisis, false)?;
                    db.registrar_bitacora(
                        "INFO",
                        "GENAI",
                        Some(&codigo),
                        &format!(
                            "Análisis GenAI completado (aplica_a_aap={}, areas={}, novedades={}, modificaciones={}).",
                            analisis.aplica_a_aap,
                            analisis.areas_dirigidas.len(),
                            analisis.novedades_exigencias.len(),
                            analisis.reiteraciones_modificaciones.len()
                        ),
                    );

                    despachar_notificacion_outlook(
                        db,
                        &codigo,
                        &registro.tipo_documento,
                        registro.nivel_jerarquico,
                        &registro.fecha_emision,
                        &registro.estatus,
                        &registro.titulo_asunto,
                        &local_path,
                        &analisis,
                        None,
                    );
                }
                Err(err_genai) => {
                    db.registrar_bitacora(
                        "ERROR",
                        "GENAI",
                        Some(&codigo),
                        &format!(
                            "Falló conexión/análisis con Gemini: {err_genai}. Activando recuperador local de resumen..."
                        ),
                    );

                    let contingencia = generar_analisis_contingencia(
                        &registro.tipo_documento,
                        &registro.titulo_asunto,
                        &registro.contenido_texto,
                    );

                    guardar_clasificacion_db(db, doc_id, &contingencia, true)?;
                    db.registrar_bitacora(
                        "WARN",
                        "RECUPERADOR",
                        Some(&codigo),
                        "Resumen de contingencia local guardado y agendado para recuperación automática con GenAI.",
                    );

                    despachar_notificacion_outlook(
                        db,
                        &codigo,
                        &registro.tipo_documento,
                        registro.nivel_jerarquico,
                        &registro.fecha_emision,
                        &registro.estatus,
                        &registro.titulo_asunto,
                        &local_path,
                        &contingencia,
                        Some("Contingencia Local"),
                    );
                }
            }
        } else {
            // Documento escaneado sin texto suficiente: generamos resumen preventivo desde el asunto oficial
            let respaldo_ocr = generar_analisis_contingencia(
                &registro.tipo_documento,
                &registro.titulo_asunto,
                "",
            );
            guardar_clasificacion_db(db, doc_id, &respaldo_ocr, false)?;
            db.registrar_bitacora(
                "WARN",
                "RECUPERADOR",
                Some(&codigo),
                "Documento sin texto extraíble (OCR pendiente); se generó resumen preventivo basado en el asunto oficial.",
            );

            despachar_notificacion_outlook(
                db,
                &codigo,
                &registro.tipo_documento,
                registro.nivel_jerarquico,
                &registro.fecha_emision,
                &registro.estatus,
                &registro.titulo_asunto,
                &local_path,
                &respaldo_ocr,
                Some("Revisión Manual PDF"),
            );
        }
    }

    db.registrar_bitacora(
        "INFO",
        "WATCHER",
        None,
        &format!(
            "Ciclo finalizado. Nuevas normas ingeridas: {novedades_procesadas} | Resúmenes IA recuperados: {recuperadas_genai}"
        ),
    );

    Ok(())
}
