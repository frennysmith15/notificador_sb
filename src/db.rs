use rusqlite::{Connection, Result, params};
use std::collections::HashSet;

pub struct NormaRegistro {
    pub codigo_oficial: String,
    pub tipo_documento: String,
    pub nivel_jerarquico: i32,
    pub titulo_asunto: String,
    pub fecha_emision: String,
    pub estatus: String,
    pub archivo_ruta: String,
    pub contenido_texto: String,
}

pub struct ClasificacionRegistro {
    pub documento_id: i64,
    pub aplica_a_aap: bool,
    pub introduccion: String,
    pub areas_dirigidas_json: String,
    pub novedades_exigencias_json: String,
    pub reiteraciones_modificaciones_json: String,
    pub informaciones_gobernanza_plazos: String,
    pub plazo_dias: Option<i32>,
    pub fecha_limite: Option<String>,
    pub es_contingencia: bool,
}

pub struct NormaPendienteGenAi {
    pub id: i64,
    pub codigo_oficial: String,
    pub tipo_documento: String,
    pub nivel_jerarquico: i32,
    pub titulo_asunto: String,
    pub fecha_emision: String,
    pub estatus: String,
    pub archivo_ruta: String,
    pub contenido_texto: String,
    pub tiene_contingencia_previa: bool,
}

pub struct BaseDatos {
    conn: Connection,
}

impl BaseDatos {
    pub fn inicializar(ruta_db: &str) -> Result<Self> {
        let conn = Connection::open(ruta_db)?;
        conn.execute("PRAGMA foreign_keys = ON;", [])?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS documentos_normativos (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                codigo_oficial TEXT UNIQUE NOT NULL,
                tipo_documento TEXT NOT NULL,
                nivel_jerarquico INTEGER NOT NULL,
                titulo_asunto TEXT NOT NULL,
                fecha_emision TEXT NOT NULL,
                estatus TEXT NOT NULL,
                archivo_ruta TEXT NOT NULL,
                contenido_texto TEXT NOT NULL,
                fecha_ingesta DATETIME DEFAULT (datetime('now', 'localtime'))
            )",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS clasificacion_documental (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                documento_id INTEGER UNIQUE NOT NULL,
                resumen_ejecutivo TEXT NOT NULL,
                aplica_a_aap INTEGER NOT NULL,
                justificacion_clasificacion TEXT NOT NULL,
                plazo_dias INTEGER,
                fecha_limite TEXT,
                departamentos_impactados TEXT NOT NULL,
                introduccion TEXT NOT NULL DEFAULT '',
                areas_dirigidas TEXT NOT NULL DEFAULT '[]',
                novedades_exigencias TEXT NOT NULL DEFAULT '[]',
                reiteraciones_modificaciones TEXT NOT NULL DEFAULT '[]',
                informaciones_gobernanza_plazos TEXT NOT NULL DEFAULT '',
                es_contingencia INTEGER NOT NULL DEFAULT 0,
                fecha_clasificacion DATETIME DEFAULT (datetime('now', 'localtime')),
                FOREIGN KEY (documento_id) REFERENCES documentos_normativos(id) ON DELETE CASCADE
            )",
            [],
        )?;

        // Migraciones suaves para bases `sb_monitor.db` creadas con esquemas previos
        let migraciones = [
            (
                "es_contingencia",
                "ALTER TABLE clasificacion_documental ADD COLUMN es_contingencia INTEGER NOT NULL DEFAULT 0",
            ),
            (
                "introduccion",
                "ALTER TABLE clasificacion_documental ADD COLUMN introduccion TEXT NOT NULL DEFAULT ''",
            ),
            (
                "areas_dirigidas",
                "ALTER TABLE clasificacion_documental ADD COLUMN areas_dirigidas TEXT NOT NULL DEFAULT '[]'",
            ),
            (
                "novedades_exigencias",
                "ALTER TABLE clasificacion_documental ADD COLUMN novedades_exigencias TEXT NOT NULL DEFAULT '[]'",
            ),
            (
                "reiteraciones_modificaciones",
                "ALTER TABLE clasificacion_documental ADD COLUMN reiteraciones_modificaciones TEXT NOT NULL DEFAULT '[]'",
            ),
            (
                "informaciones_gobernanza_plazos",
                "ALTER TABLE clasificacion_documental ADD COLUMN informaciones_gobernanza_plazos TEXT NOT NULL DEFAULT ''",
            ),
        ];

        for (columna, sql) in migraciones {
            if !Self::columna_existe(&conn, "clasificacion_documental", columna)? {
                conn.execute(sql, [])?;
            }
        }

        // Tabla sencilla de bitácora para auditar todo el flujo operativo en `sb_monitor.db`
        conn.execute(
            "CREATE TABLE IF NOT EXISTS bitacora (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                fecha_evento DATETIME DEFAULT (datetime('now', 'localtime')),
                nivel TEXT NOT NULL,
                modulo TEXT NOT NULL,
                codigo_norma TEXT,
                mensaje TEXT NOT NULL
            )",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_bitacora_fecha ON bitacora(fecha_evento)",
            [],
        )?;

        Ok(Self { conn })
    }

    fn columna_existe(conn: &Connection, tabla: &str, columna: &str) -> Result<bool> {
        let pragma = format!("PRAGMA table_info({tabla})");
        let mut stmt = conn.prepare(&pragma)?;
        let nombres = stmt.query_map([], |row| row.get::<_, String>(1))?;

        for nombre in nombres {
            if nombre?.eq_ignore_ascii_case(columna) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Registra un evento en la tabla `bitacora` de `sb_monitor.db` y lo muestra en consola.
    pub fn registrar_bitacora(
        &self,
        nivel: &str,
        modulo: &str,
        codigo_norma: Option<&str>,
        mensaje: &str,
    ) {
        let prefijo = match nivel {
            "ERROR" => "[!]",
            "WARN" => "[~]",
            _ => "[>]",
        };

        match codigo_norma {
            Some(cod) => println!("{prefijo} [{modulo} | {cod}] {mensaje}"),
            None => println!("{prefijo} [{modulo}] {mensaje}"),
        }

        if let Err(e) = self.conn.execute(
            "INSERT INTO bitacora (nivel, modulo, codigo_norma, mensaje) VALUES (?1, ?2, ?3, ?4)",
            params![nivel, modulo, codigo_norma, mensaje],
        ) {
            eprintln!("[!] Error guardando evento en bitácora SQLite: {e}");
        }
    }

    pub fn obtener_id_por_codigo(&self, codigo: &str) -> Result<i64> {
        self.conn.query_row(
            "SELECT id FROM documentos_normativos WHERE codigo_oficial = ?1",
            params![codigo],
            |row| row.get(0),
        )
    }

    pub fn guardar_clasificacion(&self, reg: &ClasificacionRegistro) -> Result<()> {
        self.conn.execute(
            "INSERT INTO clasificacion_documental (
                documento_id, resumen_ejecutivo, aplica_a_aap,
                justificacion_clasificacion, plazo_dias, fecha_limite,
                departamentos_impactados, introduccion, areas_dirigidas,
                novedades_exigencias, reiteraciones_modificaciones,
                informaciones_gobernanza_plazos, es_contingencia
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(documento_id) DO UPDATE SET
                resumen_ejecutivo = excluded.resumen_ejecutivo,
                aplica_a_aap = excluded.aplica_a_aap,
                justificacion_clasificacion = excluded.justificacion_clasificacion,
                plazo_dias = excluded.plazo_dias,
                fecha_limite = excluded.fecha_limite,
                departamentos_impactados = excluded.departamentos_impactados,
                introduccion = excluded.introduccion,
                areas_dirigidas = excluded.areas_dirigidas,
                novedades_exigencias = excluded.novedades_exigencias,
                reiteraciones_modificaciones = excluded.reiteraciones_modificaciones,
                informaciones_gobernanza_plazos = excluded.informaciones_gobernanza_plazos,
                es_contingencia = excluded.es_contingencia,
                fecha_clasificacion = datetime('now', 'localtime')",
            params![
                reg.documento_id,
                reg.introduccion,
                if reg.aplica_a_aap { 1 } else { 0 },
                reg.informaciones_gobernanza_plazos,
                reg.plazo_dias,
                reg.fecha_limite,
                reg.areas_dirigidas_json,
                reg.introduccion,
                reg.areas_dirigidas_json,
                reg.novedades_exigencias_json,
                reg.reiteraciones_modificaciones_json,
                reg.informaciones_gobernanza_plazos,
                if reg.es_contingencia { 1 } else { 0 },
            ],
        )?;
        Ok(())
    }

    /// Obtiene las normas con texto extraído válido (>= 100 caracteres) que no tienen
    /// clasificación aún o cuyo resumen fue generado en modo contingencia por fallo de GenAI.
    pub fn obtener_normas_pendientes_genai(&self) -> Result<Vec<NormaPendienteGenAi>> {
        let mut stmt = self.conn.prepare(
            "SELECT
                d.id,
                d.codigo_oficial,
                d.tipo_documento,
                d.nivel_jerarquico,
                d.titulo_asunto,
                d.fecha_emision,
                d.estatus,
                d.archivo_ruta,
                d.contenido_texto,
                CASE WHEN c.id IS NOT NULL THEN 1 ELSE 0 END AS tiene_contingencia
             FROM documentos_normativos d
             LEFT JOIN clasificacion_documental c ON c.documento_id = d.id
             WHERE LENGTH(d.contenido_texto) >= 100
               AND (c.id IS NULL OR c.es_contingencia = 1)
             ORDER BY d.id ASC",
        )?;

        let filas = stmt.query_map([], |row| {
            let flag_contingencia: i32 = row.get(9)?;
            Ok(NormaPendienteGenAi {
                id: row.get(0)?,
                codigo_oficial: row.get(1)?,
                tipo_documento: row.get(2)?,
                nivel_jerarquico: row.get(3)?,
                titulo_asunto: row.get(4)?,
                fecha_emision: row.get(5)?,
                estatus: row.get(6)?,
                archivo_ruta: row.get(7)?,
                contenido_texto: row.get(8)?,
                tiene_contingencia_previa: flag_contingencia == 1,
            })
        })?;

        let mut pendientes = Vec::new();
        for item in filas {
            pendientes.push(item?);
        }
        Ok(pendientes)
    }

    pub fn obtener_codigos_registrados(&self) -> Result<HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT codigo_oficial FROM documentos_normativos")?;

        let filas = stmt.query_map([], |row| {
            let codigo: String = row.get(0)?;
            Ok(codigo.trim().to_uppercase())
        })?;

        let mut set = HashSet::new();
        for codigo in filas {
            set.insert(codigo?);
        }
        Ok(set)
    }

    pub fn insertar_o_actualizar(&self, norma: &NormaRegistro) -> Result<()> {
        self.conn.execute(
            "INSERT INTO documentos_normativos (
                codigo_oficial, tipo_documento, nivel_jerarquico,
                titulo_asunto, fecha_emision, estatus, archivo_ruta, contenido_texto
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(codigo_oficial) DO UPDATE SET
                contenido_texto = excluded.contenido_texto,
                archivo_ruta = excluded.archivo_ruta",
            params![
                norma.codigo_oficial,
                norma.tipo_documento,
                norma.nivel_jerarquico,
                norma.titulo_asunto,
                norma.fecha_emision,
                norma.estatus,
                norma.archivo_ruta,
                norma.contenido_texto,
            ],
        )?;
        Ok(())
    }
}
