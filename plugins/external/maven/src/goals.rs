//! The goals of the plugins that are used most. The ones of any other would need Maven to run.

/// The goals of a plugin that are run by hand, or none if it is not a known one.
pub fn of(group: &str, artifact: &str) -> &'static [&'static str] {
    match (group, artifact) {
        ("org.apache.maven.plugins", _) => apache(artifact),
        ("org.codehaus.mojo", "versions-maven-plugin") => {
            &["display-dependency-updates", "display-plugin-updates"]
        }
        ("org.codehaus.mojo", "exec-maven-plugin") => &["java", "exec"],
        ("org.codehaus.mojo", "flatten-maven-plugin") => &["flatten", "clean"],
        ("org.springframework.boot", "spring-boot-maven-plugin") => {
            &["run", "build-image", "repackage"]
        }
        ("io.quarkus" | "io.quarkus.platform", "quarkus-maven-plugin") => &["dev", "build"],
        ("com.google.cloud.tools", "jib-maven-plugin") => &["build", "dockerBuild", "buildTar"],
        ("com.diffplug.spotless", "spotless-maven-plugin") => &["check", "apply"],
        ("com.github.spotbugs", "spotbugs-maven-plugin") => &["check", "gui"],
        ("org.eclipse.jetty", "jetty-maven-plugin") => &["run"],
        ("org.flywaydb", "flyway-maven-plugin") => &["info", "migrate", "validate"],
        ("org.jacoco", "jacoco-maven-plugin") => &["report", "check"],
        ("org.jetbrains.kotlin", "kotlin-maven-plugin") => &["compile", "test-compile"],
        ("org.liquibase", "liquibase-maven-plugin") => &["status", "update"],
        ("org.openapitools", "openapi-generator-maven-plugin") => &["generate"],
        ("org.owasp", "dependency-check-maven") => &["check"],
        ("org.pitest", "pitest-maven") => &["mutationCoverage"],
        ("org.sonarsource.scanner.maven", "sonar-maven-plugin") => &["sonar"],
        _ => &[],
    }
}

fn apache(artifact: &str) -> &'static [&'static str] {
    let name = artifact.strip_prefix("maven-").unwrap_or(artifact);
    match name.strip_suffix("-plugin").unwrap_or(name) {
        "assembly" => &["single"],
        "checkstyle" => &["check", "checkstyle"],
        "clean" => &["clean"],
        "compiler" => &["compile", "testCompile"],
        "dependency" => &["tree", "analyze", "resolve"],
        "failsafe" => &["integration-test", "verify"],
        "help" => &["effective-pom", "active-profiles"],
        "jar" => &["jar", "test-jar"],
        "javadoc" => &["javadoc", "jar"],
        "pmd" => &["check", "pmd"],
        "resources" => &["resources", "testResources"],
        "shade" => &["shade"],
        "site" => &["site", "run"],
        "source" => &["jar"],
        "surefire" => &["test"],
        "war" => &["war", "exploded"],
        _ => &[],
    }
}

/// How Maven calls a plugin: `spring-boot` is `spring-boot-maven-plugin`.
pub fn prefix(artifact: &str) -> &str {
    let ends = ["-maven-plugin", "-maven"];
    (artifact.strip_prefix("maven-"))
        .and_then(|name| name.strip_suffix("-plugin"))
        .or_else(|| ends.iter().find_map(|end| artifact.strip_suffix(end)))
        .filter(|name| !name.is_empty())
        .unwrap_or(artifact)
}
