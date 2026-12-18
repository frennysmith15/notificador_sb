use image::ImageFormat;
use image::imageops::{FilterType, resize};
use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

const UPLOADED_PNG_FALLBACK: &str = r"C:\Users\Frenny De La Cruz\.gemini\antigravity\brain\8d8b0e31-1781-44dc-abdd-4a57e655aed1\.user_uploaded\media_1796410924183_582171f1.png";

fn main() {
    println!("cargo:rerun-if-changed=icono.ico");
    println!("cargo:rerun-if-changed=icono.png");

    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "windows" {
        return;
    }

    let ruta_ico = Path::new("icono.ico");

    // 1. Si aún no existe `icono.ico` en la raíz, lo generamos desde el PNG
    if !ruta_ico.is_file() {
        let origen_png = localizar_png_origen().expect(
            "No se encontró 'icono.ico' ni un archivo PNG base ('icono.png') para generar el ícono.",
        );
        generar_ico_multiresolucion(&origen_png, ruta_ico)
            .expect("Error convirtiendo el PNG a formato .ico multiresolución");
    }

    // 2. Compilamos `icono.ico` directamente a un archivo `.res` nativo Win32 en puro Rust
    //    (sin depender de `rc.exe` del Windows SDK) y se lo pasamos al linker MSVC.
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("Falta OUT_DIR"));
    let ruta_res = out_dir.join("icono_app.res");

    compilar_ico_a_res_win32(ruta_ico, &ruta_res)
        .expect("Error generando el recurso binario Win32 (.res) desde 'icono.ico'");

    println!("cargo:rustc-link-arg-bins={}", ruta_res.display());
}

fn localizar_png_origen() -> Option<PathBuf> {
    let candidatos = [
        PathBuf::from("icono.png"),
        PathBuf::from("icon.png"),
        PathBuf::from("logo.png"),
        PathBuf::from(UPLOADED_PNG_FALLBACK),
    ];

    candidatos.into_iter().find(|ruta| ruta.is_file())
}

/// Convierte un archivo `.ico` en un archivo de recursos `.res` de 32 bits estándar de Windows
/// (`RT_ICON` + `RT_GROUP_ICON`) listo para ser enlazado directamente por `link.exe`.
fn compilar_ico_a_res_win32(
    ruta_ico: &Path,
    ruta_res_destino: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let ico = fs::read(ruta_ico)?;
    if ico.len() < 6 {
        return Err("El archivo 'icono.ico' es demasiado pequeño o inválido".into());
    }

    let reservado = u16::from_le_bytes([ico[0], ico[1]]);
    let tipo = u16::from_le_bytes([ico[2], ico[3]]);
    let cantidad = u16::from_le_bytes([ico[4], ico[5]]) as usize;

    if reservado != 0 || tipo != 1 || cantidad == 0 || ico.len() < 6 + cantidad * 16 {
        return Err("Encabezado ICONDIR inválido en 'icono.ico'".into());
    }

    let mut res_bytes = Vec::with_capacity(ico.len() + 512);

    // Preámbulo obligatorio de 32 bytes de todo archivo Win32 `.res`
    res_bytes.extend_from_slice(&0u32.to_le_bytes()); // DataSize = 0
    res_bytes.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32
    res_bytes.extend_from_slice(&0xFFFFu16.to_le_bytes());
    res_bytes.extend_from_slice(&0u16.to_le_bytes()); // Type = 0
    res_bytes.extend_from_slice(&0xFFFFu16.to_le_bytes());
    res_bytes.extend_from_slice(&0u16.to_le_bytes()); // Name = 0
    res_bytes.extend_from_slice(&[0u8; 16]);

    // Encabezado GRPICONDIR (6 bytes) + entradas GRPICONDIRENTRY (14 bytes c/u)
    let mut grp_icon_data = Vec::with_capacity(6 + cantidad * 14);
    grp_icon_data.extend_from_slice(&ico[0..6]);

    for idx in 0..cantidad {
        let pos = 6 + idx * 16;
        let cabecera_12 = &ico[pos..pos + 12];
        let tam_capa =
            u32::from_le_bytes([ico[pos + 8], ico[pos + 9], ico[pos + 10], ico[pos + 11]]) as usize;
        let offset_capa =
            u32::from_le_bytes([ico[pos + 12], ico[pos + 13], ico[pos + 14], ico[pos + 15]])
                as usize;

        let fin_capa = offset_capa
            .checked_add(tam_capa)
            .ok_or("Desbordamiento en offset de icono.ico")?;
        if fin_capa > ico.len() {
            return Err("Datos truncados dentro de 'icono.ico'".into());
        }

        let id_icono = (idx + 1) as u16;
        let datos_capa = &ico[offset_capa..fin_capa];

        // Registro RT_ICON (tipo = 3)
        escribir_registro_res(&mut res_bytes, 3, id_icono, 0x1010, datos_capa);

        // Entrada GRPICONDIRENTRY: primeros 12 bytes iguales a ICONDIRENTRY + nID (u16)
        grp_icon_data.extend_from_slice(cabecera_12);
        grp_icon_data.extend_from_slice(&id_icono.to_le_bytes());
    }

    // Registro RT_GROUP_ICON (tipo = 14, id = 1 para que Windows lo tome como ícono principal del .exe)
    escribir_registro_res(&mut res_bytes, 14, 1, 0x1030, &grp_icon_data);

    fs::write(ruta_res_destino, res_bytes)?;
    Ok(())
}

fn escribir_registro_res(
    out: &mut Vec<u8>,
    tipo_recurso: u16,
    id_recurso: u16,
    flags_memoria: u16,
    datos: &[u8],
) {
    out.extend_from_slice(&(datos.len() as u32).to_le_bytes()); // DataSize (sin padding)
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32 bytes
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&tipo_recurso.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&id_recurso.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&flags_memoria.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&0x0409u16.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics

    out.extend_from_slice(datos);

    // Alineación obligatoria a 4 bytes (DWORD) entre registros `.res`
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

/// Genera un archivo `.ico` nativo de Windows con capas 16x16, 32x32, 48x48 (DIB BGRA32)
/// y 256x256 (PNG alta definición) para máxima nitidez en Explorador y barra de tareas.
fn generar_ico_multiresolucion(
    ruta_png: &Path,
    ruta_ico_destino: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes_png = fs::read(ruta_png)?;
    let img_base = image::load_from_memory_with_format(&bytes_png, ImageFormat::Png)?.into_rgba8();

    let tamanos_dib: [u32; 3] = [16, 32, 48];
    let mut capas: Vec<(u8, u8, Vec<u8>)> = Vec::with_capacity(4);

    for tam in tamanos_dib {
        let escalada = resize(&img_base, tam, tam, FilterType::Lanczos3);
        let dib = codificar_capa_dib_bgra(&escalada, tam);
        capas.push((tam as u8, tam as u8, dib));
    }

    let escalada_256 = resize(&img_base, 256, 256, FilterType::Lanczos3);
    let mut png_256 = Vec::new();
    escalada_256.write_to(&mut Cursor::new(&mut png_256), ImageFormat::Png)?;
    capas.push((0, 0, png_256));

    let total_capas = capas.len() as u16;
    let mut ico_bytes = Vec::with_capacity(64 * 1024);

    ico_bytes.extend_from_slice(&0u16.to_le_bytes());
    ico_bytes.extend_from_slice(&1u16.to_le_bytes());
    ico_bytes.extend_from_slice(&total_capas.to_le_bytes());

    let mut offset_actual = 6u32 + (16u32 * u32::from(total_capas));

    for (ancho, alto, payload) in &capas {
        let tam_bytes = payload.len() as u32;
        ico_bytes.push(*ancho);
        ico_bytes.push(*alto);
        ico_bytes.push(0);
        ico_bytes.push(0);
        ico_bytes.extend_from_slice(&1u16.to_le_bytes());
        ico_bytes.extend_from_slice(&32u16.to_le_bytes());
        ico_bytes.extend_from_slice(&tam_bytes.to_le_bytes());
        ico_bytes.extend_from_slice(&offset_actual.to_le_bytes());
        offset_actual += tam_bytes;
    }

    for (_, _, payload) in capas {
        ico_bytes.extend_from_slice(&payload);
    }

    fs::write(ruta_ico_destino, ico_bytes)?;
    Ok(())
}

fn codificar_capa_dib_bgra(img: &image::RgbaImage, tam: u32) -> Vec<u8> {
    let stride_and = ((tam + 31) / 32 * 4) as usize;
    let tam_xor = (tam * tam * 4) as usize;
    let tam_and = stride_and * (tam as usize);
    let mut buf = Vec::with_capacity(40 + tam_xor + tam_and);

    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(tam as i32).to_le_bytes());
    buf.extend_from_slice(&((tam * 2) as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&32u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&((tam_xor + tam_and) as u32).to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    for y in (0..tam).rev() {
        for x in 0..tam {
            let [r, g, b, a] = img.get_pixel(x, y).0;
            buf.extend_from_slice(&[b, g, r, a]);
        }
    }

    for y in (0..tam).rev() {
        let mut fila_mask = vec![0u8; stride_and];
        for x in 0..tam {
            let alpha = img.get_pixel(x, y).0[3];
            if alpha == 0 {
                let byte_idx = (x / 8) as usize;
                let bit_idx = 7 - (x % 8);
                fila_mask[byte_idx] |= 1 << bit_idx;
            }
        }
        buf.extend_from_slice(&fila_mask);
    }

    buf
}
