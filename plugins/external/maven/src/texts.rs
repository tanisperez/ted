//! The texts of the panel, each empty state with its title and what is under it.

pub struct Texts {
    pub no_pom: (&'static str, &'static str),
    pub no_maven: (&'static str, &'static str),
    pub reload: &'static str,
    pub goal: &'static str,
    pub run: &'static str,
    pub skip_tests: &'static str,
    pub offline: &'static str,
    pub profiles: &'static str,
    pub lifecycle: &'static str,
    pub plugins: &'static str,
    pub dependencies: &'static str,
    /// The module that has the others.
    pub root: &'static str,
    /// A dependency that is a module of the folder.
    pub module: &'static str,
    pub broken: &'static str,
    pub line: &'static str,
}

impl Texts {
    pub fn of(language: &str) -> &'static Texts {
        match language {
            "es" => &SPANISH,
            _ => &ENGLISH,
        }
    }
}

const ENGLISH: Texts = Texts {
    no_pom: ("No pom.xml", "This folder has no Maven project."),
    no_maven: (
        "Maven was not found",
        "The project has no mvnw. Install Maven or add mvn to the PATH, and try again.",
    ),
    reload: "Read every pom.xml again",
    goal: "Run a goal",
    run: "Run",
    skip_tests: "Skip the tests",
    offline: "Work offline",
    profiles: "Profiles",
    lifecycle: "Lifecycle",
    plugins: "Plugins",
    dependencies: "Dependencies",
    root: "root",
    module: "module",
    broken: "Cannot be read",
    line: "line",
};

const SPANISH: Texts = Texts {
    no_pom: (
        "No hay pom.xml",
        "Esta carpeta no tiene ningún proyecto de Maven.",
    ),
    no_maven: (
        "No se encuentra Maven",
        "El proyecto no tiene mvnw. Instala Maven o añade mvn al PATH, y vuelve a intentarlo.",
    ),
    reload: "Recargar los pom.xml",
    goal: "Ejecutar un goal",
    run: "Ejecutar",
    skip_tests: "Saltar los tests",
    offline: "Sin conexión",
    profiles: "Perfiles",
    lifecycle: "Ciclo de vida",
    plugins: "Plugins",
    dependencies: "Dependencias",
    root: "raíz",
    module: "módulo",
    broken: "No se puede leer",
    line: "línea",
};
