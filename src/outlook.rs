use crate::analisis::AnalisisNormativo;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::ptr;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CLSIDFromProgID, COINIT_APARTMENTTHREADED, CoCreateInstance,
    CoInitializeEx, CoUninitialize, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPATCH_PROPERTYPUT, DISPPARAMS, IDispatch,
};
use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
use windows::core::{BSTR, GUID, HRESULT, PCWSTR, VARIANT};

const LOCALE_USER_DEFAULT: u32 = 0x0400;
const OL_MAIL_ITEM: i32 = 0;

pub struct DatosCorreoNorma<'a> {
    pub codigo: &'a str,
    pub tipo_documento: &'a str,
    pub nivel_jerarquico: i32,
    pub fecha_emision: &'a str,
    pub estatus: &'a str,
    pub asunto: &'a str,
    pub analisis: &'a AnalisisNormativo,
    pub nombre_adjunto: Option<&'a str>,
}

struct TemaAplicabilidad {
    etiqueta_estado: &'static str,
    acento_superior: &'static str,
    badge_fondo: &'static str,
    badge_borde: &'static str,
    badge_texto: &'static str,
    dictamen_borde: &'static str,
    dictamen_fondo_header: &'static str,
    dictamen_texto_header: &'static str,
}

impl TemaAplicabilidad {
    const fn desde_estado(aplica: bool) -> Self {
        if aplica {
            Self {
                etiqueta_estado: "&#9679;&nbsp; APLICA A AA&amp;P",
                acento_superior: "#D97706",
                badge_fondo: "#FEF3C7",
                badge_borde: "#F59E0B",
                badge_texto: "#92400E",
                dictamen_borde: "#D97706",
                dictamen_fondo_header: "#FFFBEB",
                dictamen_texto_header: "#92400E",
            }
        } else {
            Self {
                etiqueta_estado: "&#9675;&nbsp; INFORMATIVA &bull; NO APLICA A AA&amp;P",
                acento_superior: "#64748B",
                badge_fondo: "#1E293B",
                badge_borde: "#475569",
                badge_texto: "#E2E8F0",
                dictamen_borde: "#64748B",
                dictamen_fondo_header: "#F8FAFC",
                dictamen_texto_header: "#334155",
            }
        }
    }
}

const fn descripcion_jerarquia(nivel: i32) -> &'static str {
    match nivel {
        1 => "Rango Legal",
        2 => "Reglamentario",
        3 => "Normativo",
        _ => "Operativo",
    }
}

/// Genera un cuerpo HTML fluido y con jerarquía visual ejecutiva, compatible con el motor
/// Word/MSO de Outlook Desktop y clientes modernos (New Outlook, Web, Móvil).
pub fn generar_html_ejecutivo(datos: &DatosCorreoNorma) -> String {
    let tema = TemaAplicabilidad::desde_estado(datos.analisis.aplica_a_aap);
    let tiene_plazo = datos.analisis.plazo_adecuacion_dias.is_some()
        || datos.analisis.fecha_limite_adecuacion.is_some();

    let (plazo_corto, plazo_detalle) = match (
        datos.analisis.plazo_adecuacion_dias,
        datos.analisis.fecha_limite_adecuacion.as_deref(),
    ) {
        (Some(dias), Some(fecha)) => (
            format!("{dias} días ({fecha})"),
            format!("{dias} días calendario — Fecha límite: {fecha}"),
        ),
        (Some(dias), None) => (
            format!("{dias} días calendario"),
            format!("{dias} días calendario a partir de su publicación"),
        ),
        (None, Some(fecha)) => (
            format!("Hasta {fecha}"),
            format!("Fecha límite establecida: {fecha}"),
        ),
        (None, None) => (
            "No especificado".to_string(),
            "Sin plazo de adecuación transitorio especificado en la norma.".to_string(),
        ),
    };

    let (plazo_kpi_color, plazo_caja_fondo, plazo_caja_borde, plazo_caja_texto) = if tiene_plazo {
        ("#B45309", "#FFFBEB", "#FCD34D", "#78350F")
    } else {
        ("#334155", "#F8FAFC", "#E2E8F0", "#475569")
    };

    let total_areas = datos.analisis.areas_dirigidas.len();
    let etiqueta_conteo_areas = if total_areas == 0 {
        "SIN ÁREAS DESTINATARIAS".to_string()
    } else if total_areas == 1 {
        "1 ÁREA DESTINATARIA".to_string()
    } else {
        format!("{total_areas} ÁREAS DESTINATARIAS")
    };

    let filas_areas = construir_filas_areas(datos);
    let filas_novedades = construir_lista_puntos(
        &datos.analisis.novedades_exigencias,
        "#0F766E",
        "No se identificaron nuevas exigencias o lineamientos específicos en esta disposición.",
    );
    let filas_reiteraciones = construir_lista_puntos(
        &datos.analisis.reiteraciones_modificaciones,
        "#B45309",
        "No se registran reiteraciones ni modificaciones sobre normativa previa.",
    );

    let codigo_esc = escape_html(datos.codigo);
    let tipo_esc = escape_html(datos.tipo_documento);
    let jerarquia_desc = descripcion_jerarquia(datos.nivel_jerarquico);
    let fecha_esc = escape_html(datos.fecha_emision);
    let estatus_esc = escape_html(datos.estatus);
    let asunto_html = formatear_texto_html(datos.asunto);
    let introduccion_html = formatear_texto_html(&datos.analisis.introduccion);
    let gobernanza_plazos_html =
        formatear_texto_html(&datos.analisis.informaciones_gobernanza_plazos);
    let plazo_corto_esc = escape_html(&plazo_corto);
    let plazo_detalle_esc = escape_html(&plazo_detalle);
    let nota_adjunto_html = match datos.nombre_adjunto {
        Some(nombre) => format!(
            r#" &bull; PDF Adjunto: <strong style="color: #0F172A;">{}</strong>"#,
            escape_html(nombre)
        ),
        None => String::new(),
    };

    let mut html = String::with_capacity(12_288);
    let _ = write!(
        html,
        r#"<!DOCTYPE html>
<html lang="es" xmlns="http://www.w3.org/1999/xhtml" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<meta http-equiv="X-UA-Compatible" content="IE=edge">
<!--[if mso]>
<xml>
  <o:OfficeDocumentSettings>
    <o:AllowPNG/>
    <o:PixelsPerInch>96</o:PixelsPerInch>
  </o:OfficeDocumentSettings>
</xml>
<![endif]-->
<style type="text/css">
  body, table, td {{
    font-family: 'Century Gothic', 'Segoe UI', Arial, sans-serif;
    mso-table-lspace: 0pt;
    mso-table-rspace: 0pt;
  }}
  table {{
    border-collapse: collapse;
  }}
  @media only screen and (max-width: 720px) {{
    .outer-pad {{ padding: 10px !important; }}
    .section-pad {{ padding: 16px !important; }}
    .col-stack {{ display: block !important; width: 100% !important; }}
    .col-spacer {{ display: block !important; width: 100% !important; height: 14px !important; }}
    .kpi-cell {{
      display: block !important;
      width: 100% !important;
      border-right: none !important;
      border-bottom: 1px solid #E2E8F0 !important;
    }}
    .header-right {{ text-align: left !important; padding-top: 12px !important; }}
  }}
</style>
</head>
<body style="margin: 0; padding: 0; width: 100% !important; background-color: #E5EAF0; color: #0F172A; -webkit-text-size-adjust: 100%; -ms-text-size-adjust: 100%;">
  <!-- Lienzo fluido de ancho completo que se adapta al panel de lectura de Outlook -->
  <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #E5EAF0;">
    <tr>
      <td class="outer-pad" style="padding: 20px 24px;">
        
        <!-- Contenedor Principal Fluido -->
        <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #F3F6FA; border: 1px solid #CBD5E1; border-bottom: 3px solid #94A3B8;">
          
          <!-- Franja Superior Semántica -->
          <tr>
            <td height="5" style="height: 5px; background-color: {acento_superior}; font-size: 0; line-height: 0;">&nbsp;</td>
          </tr>

          <!-- Encabezado Institucional con Profundidad -->
          <tr>
            <td class="section-pad" style="background-color: #0B192C; padding: 24px 30px; border-bottom: 1px solid #1E293B;">
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                <tr>
                  <td class="col-stack" width="66%" valign="middle" style="vertical-align: middle;">
                    <div style="font-size: 10.5px; letter-spacing: 1.8px; text-transform: uppercase; color: #94A3B8; font-weight: bold; margin-bottom: 6px;">
                      MONITOREO REGULATORIO &bull; SUPERINTENDENCIA DE BANCOS
                    </div>
                    <div style="font-size: 22px; font-weight: bold; color: #FFFFFF; letter-spacing: 0.4px; line-height: 1.25;">
                      {codigo_esc}
                    </div>
                  </td>
                  <td class="col-stack header-right" width="34%" align="right" valign="middle" style="vertical-align: middle; text-align: right;">
                    <!-- Badge construido con tabla para conservar padding real en Outlook Word Engine -->
                    <table role="presentation" cellpadding="0" cellspacing="0" border="0" align="right" style="display: inline-table;">
                      <tr>
                        <td style="padding: 8px 14px; background-color: {badge_fondo}; border: 1px solid {badge_borde}; color: {badge_texto}; font-size: 11px; font-weight: bold; letter-spacing: 0.9px; text-transform: uppercase;">
                          {etiqueta_estado}
                        </td>
                      </tr>
                    </table>
                  </td>
                </tr>
              </table>
            </td>
          </tr>

          <!-- Banda Fluida de Indicadores Clave (4 Columnas Adaptables) -->
          <tr>
            <td style="background-color: #FFFFFF; border-bottom: 2px solid #DCE3EC;">
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                <tr>
                  <td class="kpi-cell" width="24%" valign="top" style="padding: 14px 20px; border-right: 1px solid #E2E8F0;">
                    <div style="font-size: 10px; text-transform: uppercase; letter-spacing: 1.1px; color: #64748B; font-weight: bold; margin-bottom: 4px;">
                      Tipo Documental
                    </div>
                    <div style="font-size: 13.5px; font-weight: bold; color: #0F172A;">
                      {tipo_esc}
                    </div>
                  </td>
                  <td class="kpi-cell" width="26%" valign="top" style="padding: 14px 20px; border-right: 1px solid #E2E8F0;">
                    <div style="font-size: 10px; text-transform: uppercase; letter-spacing: 1.1px; color: #64748B; font-weight: bold; margin-bottom: 4px;">
                      Jerarquía Normativa
                    </div>
                    <div style="font-size: 13.5px; font-weight: bold; color: #0F172A;">
                      Nivel {nivel} &middot; <span style="font-weight: normal; color: #475569;">{jerarquia_desc}</span>
                    </div>
                  </td>
                  <td class="kpi-cell" width="22%" valign="top" style="padding: 14px 20px; border-right: 1px solid #E2E8F0;">
                    <div style="font-size: 10px; text-transform: uppercase; letter-spacing: 1.1px; color: #64748B; font-weight: bold; margin-bottom: 4px;">
                      Fecha de Emisión
                    </div>
                    <div style="font-size: 13.5px; font-weight: bold; color: #0F172A;">
                      {fecha_esc}
                    </div>
                  </td>
                  <td class="kpi-cell" width="28%" valign="top" style="padding: 14px 20px;">
                    <div style="font-size: 10px; text-transform: uppercase; letter-spacing: 1.1px; color: #64748B; font-weight: bold; margin-bottom: 4px;">
                      Plazo de Adecuación
                    </div>
                    <div style="font-size: 13.5px; font-weight: bold; color: {plazo_kpi_color};">
                      {plazo_corto_esc}
                    </div>
                  </td>
                </tr>
              </table>
            </td>
          </tr>

          <!-- Cuerpo Interior con Tarjetas Elevadas -->
          <tr>
            <td class="section-pad" style="padding: 24px 30px;">
              
              <!-- Tarjeta 1: Asunto / Disposición Oficial -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #FFFFFF; border: 1px solid #DCE3EC; border-bottom: 3px solid #CBD5E1;">
                <tr>
                  <td width="6" style="width: 6px; background-color: #0B192C; font-size: 0; line-height: 0;">&nbsp;</td>
                  <td style="padding: 18px 22px;">
                    <div style="font-size: 10.5px; text-transform: uppercase; letter-spacing: 1.2px; color: #64748B; font-weight: bold; margin-bottom: 6px;">
                      Disposición / Asunto Oficial
                    </div>
                    <div style="font-size: 15.5px; font-weight: bold; color: #0F172A; line-height: 1.5;">
                      {asunto_html}
                    </div>
                  </td>
                </tr>
              </table>

              <!-- Espaciador compatible con Outlook MSO -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0">
                <tr><td height="18" style="height: 18px; font-size: 0; line-height: 0;">&nbsp;</td></tr>
              </table>

              <!-- Sección 1: Introducción -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #FFFFFF; border: 1px solid #DCE3EC; border-top: 3px solid #1E3A8A; border-bottom: 3px solid #CBD5E1;">
                <tr>
                  <td style="padding: 12px 20px; background-color: #F8FAFC; border-bottom: 1px solid #E2E8F0;">
                    <div style="font-size: 11px; text-transform: uppercase; letter-spacing: 1.1px; color: #1E3A8A; font-weight: bold;">
                      1. Introducción
                    </div>
                  </td>
                </tr>
                <tr>
                  <td style="padding: 18px 20px; font-size: 13.5px; color: #1E293B; line-height: 1.65;">
                    {introduccion_html}
                  </td>
                </tr>
              </table>

              <!-- Espaciador compatible con Outlook MSO -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0">
                <tr><td height="18" style="height: 18px; font-size: 0; line-height: 0;">&nbsp;</td></tr>
              </table>

              <!-- Sección 2: Áreas a las que se dirige -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #FFFFFF; border: 1px solid #DCE3EC; border-bottom: 3px solid #CBD5E1;">
                <tr>
                  <td style="padding: 14px 20px; background-color: #F8FAFC; border-bottom: 1px solid #DCE3EC;">
                    <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                      <tr>
                        <td valign="middle" style="font-size: 11px; text-transform: uppercase; letter-spacing: 1.1px; color: #0F172A; font-weight: bold;">
                          2. Áreas a las que se dirige
                        </td>
                        <td align="right" valign="middle">
                          <table role="presentation" cellpadding="0" cellspacing="0" border="0" align="right">
                            <tr>
                              <td style="padding: 3px 9px; background-color: #E2E8F0; color: #334155; font-size: 10px; font-weight: bold; letter-spacing: 0.7px;">
                                {etiqueta_conteo_areas}
                              </td>
                            </tr>
                          </table>
                        </td>
                      </tr>
                    </table>
                  </td>
                </tr>
                <tr>
                  <td style="padding: 0;">
                    <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                      <tr style="background-color: #1E293B;">
                        <td width="28%" style="padding: 10px 18px; font-size: 10.5px; font-weight: bold; text-transform: uppercase; letter-spacing: 0.9px; color: #F8FAFC; border-right: 1px solid #334155;">
                          Área / Unidad
                        </td>
                        <td width="72%" style="padding: 10px 18px; font-size: 10.5px; font-weight: bold; text-transform: uppercase; letter-spacing: 0.9px; color: #F8FAFC;">
                          Enfoque / Responsabilidad
                        </td>
                      </tr>
                      {filas_areas}
                    </table>
                  </td>
                </tr>
              </table>

              <!-- Espaciador compatible con Outlook MSO -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0">
                <tr><td height="18" style="height: 18px; font-size: 0; line-height: 0;">&nbsp;</td></tr>
              </table>

              <!-- Secciones 3 y 4: Rejilla Adaptativa de 2 Columnas (Novedades y Exigencias + Reiteraciones y Modificaciones) -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                <tr>
                  <!-- Columna Izquierda: Novedades y Exigencias -->
                  <td class="col-stack" width="49%" valign="top" style="vertical-align: top;">
                    <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #FFFFFF; border: 1px solid #DCE3EC; border-top: 3px solid #0F766E; border-bottom: 3px solid #CBD5E1;">
                      <tr>
                        <td style="padding: 12px 20px; background-color: #F0FDFA; border-bottom: 1px solid #CCFBF1;">
                          <div style="font-size: 11px; text-transform: uppercase; letter-spacing: 1.1px; color: #0F766E; font-weight: bold;">
                            3. Novedades y Exigencias
                          </div>
                        </td>
                      </tr>
                      <tr>
                        <td style="padding: 16px 20px;">
                          <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                            {filas_novedades}
                          </table>
                        </td>
                      </tr>
                    </table>
                  </td>

                  <!-- Separador Horizontal Fluido -->
                  <td class="col-spacer" width="2%" style="font-size: 0; line-height: 0;">&nbsp;</td>

                  <!-- Columna Derecha: Reiteraciones y Modificaciones -->
                  <td class="col-stack" width="49%" valign="top" style="vertical-align: top;">
                    <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #FFFFFF; border: 1px solid #DCE3EC; border-top: 3px solid #B45309; border-bottom: 3px solid #CBD5E1;">
                      <tr>
                        <td style="padding: 12px 20px; background-color: #FFFBEB; border-bottom: 1px solid #FDE68A;">
                          <div style="font-size: 11px; text-transform: uppercase; letter-spacing: 1.1px; color: #92400E; font-weight: bold;">
                            4. Reiteraciones y Modificaciones
                          </div>
                        </td>
                      </tr>
                      <tr>
                        <td style="padding: 16px 20px;">
                          <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                            {filas_reiteraciones}
                          </table>
                        </td>
                      </tr>
                    </table>
                  </td>
                </tr>
              </table>

              <!-- Espaciador compatible con Outlook MSO -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0">
                <tr><td height="18" style="height: 18px; font-size: 0; line-height: 0;">&nbsp;</td></tr>
              </table>

              <!-- Sección 5: Informaciones relevantes, Gobernanza y Plazos -->
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: #FFFFFF; border: 1px solid #DCE3EC; border-top: 3px solid {dictamen_borde}; border-bottom: 3px solid #CBD5E1;">
                <tr>
                  <td style="padding: 12px 20px; background-color: {dictamen_fondo_header}; border-bottom: 1px solid #E2E8F0;">
                    <div style="font-size: 11px; text-transform: uppercase; letter-spacing: 1.1px; color: {dictamen_texto_header}; font-weight: bold;">
                      5. Informaciones Relevantes, Gobernanza y Plazos
                    </div>
                  </td>
                </tr>
                <tr>
                  <td style="padding: 18px 20px; font-size: 13.5px; color: #334155; line-height: 1.65;">
                    {gobernanza_plazos_html}
                  </td>
                </tr>
                <tr>
                  <td style="padding: 0 20px 18px 20px;">
                    <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%; background-color: {plazo_caja_fondo}; border: 1px solid {plazo_caja_borde};">
                      <tr>
                        <td style="padding: 10px 14px; font-size: 12px; color: {plazo_caja_texto}; line-height: 1.45;">
                          <strong style="text-transform: uppercase; font-size: 10.5px; letter-spacing: 0.8px;">Régimen de Plazo:</strong><br>
                          {plazo_detalle_esc}
                        </td>
                      </tr>
                    </table>
                  </td>
                </tr>
              </table>

            </td>
          </tr>

          <!-- Pie Institucional -->
          <tr>
            <td class="section-pad" style="padding: 16px 30px; background-color: #E9EEF5; border-top: 1px solid #CBD5E1;">
              <table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="width: 100%;">
                <tr>
                  <td class="col-stack" valign="middle" style="font-size: 11px; color: #475569;">
                    <strong>Sistema Automatizado de Vigilancia Normativa</strong> &bull; Cumplimiento Regulatorio AA&amp;P
                  </td>
                  <td class="col-stack header-right" align="right" valign="middle" style="font-size: 11px; color: #475569; text-align: right;">
                    Estatus en Portal SB: <strong style="color: #0F172A;">{estatus_esc}</strong>{nota_adjunto_html}
                  </td>
                </tr>
              </table>
            </td>
          </tr>

        </table>
      </td>
    </tr>
  </table>
</body>
</html>"#,
        acento_superior = tema.acento_superior,
        codigo_esc = codigo_esc,
        badge_fondo = tema.badge_fondo,
        badge_borde = tema.badge_borde,
        badge_texto = tema.badge_texto,
        etiqueta_estado = tema.etiqueta_estado,
        tipo_esc = tipo_esc,
        nivel = datos.nivel_jerarquico,
        jerarquia_desc = jerarquia_desc,
        fecha_esc = fecha_esc,
        plazo_kpi_color = plazo_kpi_color,
        plazo_corto_esc = plazo_corto_esc,
        asunto_html = asunto_html,
        introduccion_html = introduccion_html,
        etiqueta_conteo_areas = etiqueta_conteo_areas,
        filas_areas = filas_areas,
        filas_novedades = filas_novedades,
        filas_reiteraciones = filas_reiteraciones,
        dictamen_borde = tema.dictamen_borde,
        dictamen_fondo_header = tema.dictamen_fondo_header,
        dictamen_texto_header = tema.dictamen_texto_header,
        gobernanza_plazos_html = gobernanza_plazos_html,
        plazo_caja_fondo = plazo_caja_fondo,
        plazo_caja_borde = plazo_caja_borde,
        plazo_caja_texto = plazo_caja_texto,
        plazo_detalle_esc = plazo_detalle_esc,
        estatus_esc = estatus_esc,
        nota_adjunto_html = nota_adjunto_html,
    );

    html
}

fn construir_filas_areas(datos: &DatosCorreoNorma) -> String {
    if datos.analisis.areas_dirigidas.is_empty() {
        return r#"<tr>
            <td colspan="2" style="padding: 18px 20px; background-color: #FFFFFF; color: #64748B; font-size: 13px; text-align: center; font-style: italic;">
                No se identificaron áreas destinatarias específicas para esta disposición.
            </td>
        </tr>"#
            .to_string();
    }

    let mut buffer = String::with_capacity(datos.analisis.areas_dirigidas.len() * 480);

    for (idx, item) in datos.analisis.areas_dirigidas.iter().enumerate() {
        let fondo_fila = if idx % 2 == 0 { "#FFFFFF" } else { "#F8FAFC" };
        let area_esc = escape_html(&item.area);
        let enfoque_html = formatear_texto_html(&item.enfoque);

        let _ = write!(
            buffer,
            r#"<tr style="background-color: {fondo_fila};">
                <td width="28%" valign="top" style="padding: 13px 18px; border-bottom: 1px solid #E2E8F0; border-right: 1px solid #EEF2F6; vertical-align: top;">
                    <table role="presentation" cellpadding="0" cellspacing="0" border="0">
                        <tr>
                            <td style="padding: 4px 10px; background-color: #EFF6FF; border: 1px solid #BFDBFE; color: #1E3A8A; font-size: 12px; font-weight: bold;">
                                {area_esc}
                            </td>
                        </tr>
                    </table>
                </td>
                <td width="72%" valign="top" style="padding: 13px 18px; border-bottom: 1px solid #E2E8F0; color: #1E293B; font-size: 13px; line-height: 1.55; vertical-align: top;">
                    {enfoque_html}
                </td>
            </tr>"#
        );
    }

    buffer
}

fn construir_lista_puntos(items: &[String], color_vineta: &str, mensaje_vacio: &str) -> String {
    let validos: Vec<&str> = items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    if validos.is_empty() {
        return format!(
            r#"<tr>
                <td style="font-size: 13px; color: #64748B; font-style: italic; line-height: 1.55;">
                    {}
                </td>
            </tr>"#,
            escape_html(mensaje_vacio)
        );
    }

    let mut buffer = String::with_capacity(validos.len() * 260);
    for (idx, punto) in validos.iter().enumerate() {
        let pad_bottom = if idx + 1 < validos.len() {
            "10px"
        } else {
            "0"
        };
        let punto_html = formatear_texto_html(punto);
        let _ = write!(
            buffer,
            r#"<tr>
                <td width="16" valign="top" style="width: 16px; padding-bottom: {pad_bottom}; color: {color_vineta}; font-size: 14px; font-weight: bold; line-height: 1.5; vertical-align: top;">
                    &#9642;
                </td>
                <td valign="top" style="padding-bottom: {pad_bottom}; font-size: 13px; color: #1E293B; line-height: 1.55; vertical-align: top;">
                    {punto_html}
                </td>
            </tr>"#
        );
    }

    buffer
}

/// Escapa entidades HTML en una sola pasada sin asignaciones intermedias.
fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escapa entidades HTML y preserva saltos de línea como `<br>` para párrafos largos del análisis.
fn formatear_texto_html(input: &str) -> String {
    let limpio = input.trim();
    let mut out = String::with_capacity(limpio.len() + 32);
    let mut chars = limpio.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push_str("<br>");
            }
            '\n' => out.push_str("<br>"),
            _ => out.push(ch),
        }
    }
    out
}

/// Guardia RAII para garantizar que `CoUninitialize` se ejecute exactamente cuando corresponde,
/// incluso ante errores tempranos o pánicos, y después de liberar todos los punteros `IDispatch`.
struct ComApartmentGuard {
    debe_cerrar: bool,
}

impl ComApartmentGuard {
    fn inicializar() -> windows::core::Result<Self> {
        const RPC_E_CHANGED_MODE: HRESULT = HRESULT(0x8001_0106_u32 as i32);
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

        if hr.is_ok() {
            Ok(Self { debe_cerrar: true })
        } else if hr == RPC_E_CHANGED_MODE {
            // El hilo ya tenía COM inicializado en otro modelo (ej. MTA); no desinicializar al salir.
            Ok(Self { debe_cerrar: false })
        } else {
            hr.ok()?;
            unreachable!()
        }
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.debe_cerrar {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Normaliza una ruta de archivo para Outlook COM (absoluta y sin el prefijo extendido `\\?\`
/// que `fs::canonicalize` agrega en Windows y que Outlook rechaza en `Attachments.Add`).
fn resolver_ruta_win32_outlook(ruta: &Path) -> Result<String, Box<dyn std::error::Error>> {
    if !ruta.is_file() {
        return Err(format!("No existe el archivo para adjuntar: {}", ruta.display()).into());
    }

    let absoluta = fs::canonicalize(ruta)?;
    let texto = absoluta.to_string_lossy();

    let limpia = if let Some(unc) = texto.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = texto.strip_prefix(r"\\?\") {
        local.to_string()
    } else {
        texto.into_owned()
    };

    Ok(limpia)
}

/// Envía el correo usando la sesión local de Microsoft Outlook vía COM, incluyendo el PDF adjunto si se indica.
/// Si `solo_mostrar` es `true`, abre la ventana del borrador en pantalla sin enviarlo.
pub fn enviar_correo_outlook(
    destinatarios: &str,
    asunto: &str,
    cuerpo_html: &str,
    ruta_adjunto: Option<&Path>,
    solo_mostrar: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let destinatarios_limpios = destinatarios.trim();
    if destinatarios_limpios.is_empty() && !solo_mostrar {
        return Err("La lista de destinatarios está vacía".into());
    }

    let ruta_adjunto_win32 = match ruta_adjunto {
        Some(ruta) => Some(resolver_ruta_win32_outlook(ruta)?),
        None => None,
    };

    // `_com_guard` se declara primero para que `mail_item` y `outlook_app` hagan Drop antes de `CoUninitialize`.
    let _com_guard = ComApartmentGuard::inicializar()?;

    let prog_id: Vec<u16> = "Outlook.Application\0".encode_utf16().collect();
    let clsid: GUID = unsafe { CLSIDFromProgID(PCWSTR(prog_id.as_ptr())) }?;

    let outlook_app: IDispatch =
        unsafe { CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER) }?;

    let mut arg_item_type = [VARIANT::from(OL_MAIL_ITEM)];
    let mail_variant = unsafe {
        com_invoke(
            &outlook_app,
            "CreateItem",
            DISPATCH_METHOD,
            &mut arg_item_type,
        )
    }?;

    let mail_item = IDispatch::try_from(&mail_variant)?;

    unsafe {
        com_set_str(&mail_item, "To", destinatarios_limpios)?;
        com_set_str(&mail_item, "Subject", asunto)?;
        com_set_str(&mail_item, "HTMLBody", cuerpo_html)?;

        if let Some(ruta_pdf) = ruta_adjunto_win32.as_deref() {
            com_adjuntar_archivo(&mail_item, ruta_pdf)?;
        }

        let accion = if solo_mostrar { "Display" } else { "Send" };
        com_invoke(&mail_item, accion, DISPATCH_METHOD, &mut [])?;
    }

    Ok(())
}

unsafe fn com_adjuntar_archivo(
    mail_item: &IDispatch,
    ruta_absoluta_win32: &str,
) -> windows::core::Result<()> {
    let attachments_variant =
        unsafe { com_invoke(mail_item, "Attachments", DISPATCH_PROPERTYGET, &mut []) }?;
    let attachments_disp = IDispatch::try_from(&attachments_variant)?;

    let mut arg_source = [VARIANT::from(BSTR::from(ruta_absoluta_win32))];
    unsafe { com_invoke(&attachments_disp, "Add", DISPATCH_METHOD, &mut arg_source) }.map(|_| ())
}

unsafe fn com_set_str(
    disp: &IDispatch,
    propiedad: &str,
    valor: &str,
) -> windows::core::Result<()> {
    let mut args = [VARIANT::from(BSTR::from(valor))];
    unsafe { com_invoke(disp, propiedad, DISPATCH_PROPERTYPUT, &mut args) }.map(|_| ())
}

unsafe fn com_invoke(
    disp: &IDispatch,
    nombre_miembro: &str,
    flags: DISPATCH_FLAGS,
    args: &mut [VARIANT],
) -> windows::core::Result<VARIANT> {
    let nombre_utf16: Vec<u16> = nombre_miembro
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let nombres = [PCWSTR(nombre_utf16.as_ptr())];
    let mut dispid = 0i32;

    unsafe {
        disp.GetIDsOfNames(
            &GUID::default(),
            nombres.as_ptr(),
            1,
            LOCALE_USER_DEFAULT,
            &mut dispid,
        )
    }?;

    // La convención IDispatch exige los argumentos posicionales en orden inverso en `rgvarg`.
    if args.len() > 1 {
        args.reverse();
    }

    let mut dispid_named = DISPID_PROPERTYPUT;
    let mut params = DISPPARAMS {
        rgvarg: if args.is_empty() {
            ptr::null_mut()
        } else {
            args.as_mut_ptr()
        },
        cArgs: args.len() as u32,
        rgdispidNamedArgs: if flags == DISPATCH_PROPERTYPUT {
            &mut dispid_named
        } else {
            ptr::null_mut()
        },
        cNamedArgs: if flags == DISPATCH_PROPERTYPUT { 1 } else { 0 },
    };

    let mut resultado = VARIANT::default();

    unsafe {
        disp.Invoke(
            dispid,
            &GUID::default(),
            LOCALE_USER_DEFAULT,
            flags,
            &mut params,
            Some(&mut resultado),
            None,
            None,
        )
    }?;

    Ok(resultado)
}

