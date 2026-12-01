use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

struct Fixture {
    temp: TempDir,
    repository: PathBuf,
    config: PathBuf,
    data: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("repository");
        let config = temp.path().join("config");
        let data = temp.path().join("data");
        fs::create_dir_all(repository.join("skills/demo")).unwrap();
        git(&repository, &["init", "-b", "main"]);
        git(&repository, &["config", "core.autocrlf", "false"]);
        fs::write(repository.join("skills/demo/SKILL.md"), "remote\n").unwrap();
        fs::write(
            repository.join("skills/demo/binary"),
            [0, 255, 128, 10, 13].repeat(32 * 1024),
        )
        .unwrap();
        fs::write(
            repository.join("skills/demo/run"),
            "#!/bin/sh\necho hello\n",
        )
        .unwrap();
        fs::write(repository.join("unselected"), "excluded").unwrap();
        git(&repository, &["add", "."]);
        git(
            &repository,
            &["update-index", "--chmod=+x", "skills/demo/run"],
        );
        commit(&repository);
        let fixture = Self {
            temp,
            repository,
            config,
            data,
        };
        fixture.configure(
            "targets = [\"${YAASM_TEST_MISSING}\"]\n",
            "[skills.live]\nsource = \"local\"\npath = \"${YAASM_TEST_MISSING}/absent\"\n",
        );
        success(fixture.command(&["update"]).output().unwrap());
        fixture
    }

    fn configure(&self, targets: &str, locals: &str) {
        fs::create_dir_all(&self.config).unwrap();
        fs::write(self.config.join("config.toml"), format!(
            "version = 1\n{targets}\n[sources.origin]\ngit = {}\nref = \"main\"\n[skills.demo]\nsource = \"origin\"\npath = \"skills/demo\"\n{locals}",
            toml::Value::String(self.repository.to_string_lossy().into_owned()),
        )).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        command(&self.config, &self.data, args)
    }

    fn build(&self, name: &str) -> PathBuf {
        let bundle = self.temp.path().join(name);
        success(
            self.command(&["bundle", "--output"])
                .arg(&bundle)
                .output()
                .unwrap(),
        );
        bundle
    }

    fn target(&self) -> PathBuf {
        let target = self.temp.path().join("target");
        self.configure(
            &format!(
                "targets = [{}]\n",
                toml::Value::String(target.to_string_lossy().into_owned())
            ),
            "",
        );
        target
    }

    fn offline(&self, data: &Path, bundle: &Path) -> Command {
        let bin = self.temp.path().join("empty-bin");
        fs::create_dir_all(&bin).unwrap();
        #[cfg(unix)]
        for program in ["git", "gh"] {
            use std::os::unix::fs::PermissionsExt;
            let path = bin.join(program);
            fs::write(
                &path,
                "#!/bin/sh\nprintf attempted >> \"$YAASM_PROCESS_LOG\"\nexit 99\n",
            )
            .unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut command = command(&self.config, data, &["deploy", "--bundle"]);
        command
            .arg(bundle)
            .env("PATH", &bin)
            .env("YAASM_PROCESS_LOG", self.temp.path().join("process.log"));
        command
    }
}

fn command(config: &Path, data: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yaasm"));
    command
        .arg("--config-dir")
        .arg(config)
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .env_remove("YAASM_TEST_MISSING")
        .env("HOME", config.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "");
    command
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn failure(output: Output, message: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(message),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git(repository: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn commit(repository: &Path) {
    git(
        repository,
        &[
            "-c",
            "user.name=YAASM Test",
            "-c",
            "user.email=yaasm@example.invalid",
            "commit",
            "-m",
            "skills",
        ],
    );
}

fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, result: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, result);
            } else {
                result.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut result = BTreeMap::new();
    visit(root, root, &mut result);
    result
}

fn read_only(root: &Path, enabled: bool) {
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read_only(&path, enabled);
        } else {
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                permissions.set_mode(if enabled { 0o444 } else { 0o644 });
            }
            #[cfg(windows)]
            permissions.set_readonly(enabled);
            fs::set_permissions(&path, permissions).unwrap();
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            root,
            fs::Permissions::from_mode(if enabled { 0o555 } else { 0o755 }),
        )
        .unwrap();
    }
}

#[test]
fn bundle_reuses_a_relative_local_repository_cache() {
    let fixture = Fixture::new();
    let config = fs::read_to_string(fixture.config.join("config.toml")).unwrap();
    fs::write(
        fixture.config.join("config.toml"),
        config.replace(
            &toml::Value::String(fixture.repository.to_string_lossy().into_owned()).to_string(),
            "\"../repository\"",
        ),
    )
    .unwrap();
    success(
        fixture
            .command(&["update"])
            .current_dir(&fixture.config)
            .output()
            .unwrap(),
    );
    git(
        &fixture.data.join("repos/origin"),
        &[
            "remote",
            "set-url",
            "origin",
            fixture.repository.to_str().unwrap(),
        ],
    );
    let marker = fixture.data.join("repos/origin/.git/cache-marker");
    fs::write(&marker, "existing cache").unwrap();
    success(
        fixture
            .command(&["bundle", "--output"])
            .arg(fixture.temp.path().join("bundle"))
            .current_dir(&fixture.config)
            .output()
            .unwrap(),
    );
    assert_eq!(fs::read_to_string(marker).unwrap(), "existing cache");
}

#[test]
fn bundle_replaces_a_cache_from_another_repository_with_the_same_source_name() {
    let old = Fixture::new();
    let current = Fixture::new();
    fs::write(
        current.repository.join("skills/demo/SKILL.md"),
        "new repository\n",
    )
    .unwrap();
    git(&current.repository, &["add", "."]);
    commit(&current.repository);
    success(current.command(&["update"]).output().unwrap());
    let target = current.target();
    fs::copy(
        current.config.join("config.toml"),
        old.config.join("config.toml"),
    )
    .unwrap();
    fs::copy(
        current.config.join("lock.toml"),
        old.config.join("lock.toml"),
    )
    .unwrap();
    let bundle = old.build("bundle");
    success(old.offline(&old.data, &bundle).output().unwrap());
    assert_eq!(
        fs::read_to_string(target.join("demo/SKILL.md")).unwrap(),
        "new repository\n"
    );
}

#[test]
fn remote_bundle_is_deterministic_and_deploys_live_locals_offline_after_relocation() {
    let fixture = Fixture::new();
    git(
        &fixture.data.join("repos/origin"),
        &["config", "core.autocrlf", "true"],
    );
    assert!(!fixture.data.join("skills/demo").exists());
    let lock = fs::read(fixture.config.join("lock.toml")).unwrap();
    let first = fixture.build("bundle-one");
    let expected = tree(&first);
    assert!(
        !fs::read_to_string(first.join("bundle.toml"))
            .unwrap()
            .contains(fixture.temp.path().to_str().unwrap())
    );
    let local = fixture.config.join("live");
    fs::create_dir(&local).unwrap();
    fs::write(local.join("SKILL.md"), "editable").unwrap();
    fixture.configure("targets = [\"${YAASM_TEST_MISSING}/different-target\"]\n", "[skills.renamed-local]\nsource = \"local\"\npath = \"${YAASM_TEST_MISSING}/different-local\"\n");
    let second = fixture.temp.path().join("bundle-two");
    fs::remove_file(fixture.config.join(".process.lock")).unwrap();
    read_only(&fixture.config, true);
    success(
        command(
            &fixture.config,
            &fixture.temp.path().join("cold-builder"),
            &["bundle", "--output"],
        )
        .arg(&second)
        .env_remove("HOME")
        .output()
        .unwrap(),
    );
    assert!(!fixture.config.join(".process.lock").exists());
    read_only(&fixture.config, false);
    assert_eq!(expected, tree(&second));
    assert_eq!(lock, fs::read(fixture.config.join("lock.toml")).unwrap());
    let moved = fixture.temp.path().join("relocated");
    fs::rename(&second, &moved).unwrap();
    let target = fixture.temp.path().join("target");
    fixture.configure(
        &format!(
            "targets = [{}]\n",
            toml::Value::String(target.to_string_lossy().into_owned())
        ),
        "[skills.live]\nsource = \"local\"\npath = \"${YAASM_CONFIG_DIR}/live\"\n",
    );
    let cold = fixture.temp.path().join("cold-deployment");
    fs::remove_dir_all(&fixture.repository).unwrap();
    read_only(&fixture.config, true);
    read_only(&moved, true);
    success(fixture.offline(&cold, &moved).output().unwrap());
    assert!(!fixture.config.join(".process.lock").exists());
    assert!(!fixture.temp.path().join("process.log").exists());
    assert_eq!(
        fs::read(target.join("demo/binary")).unwrap(),
        [0, 255, 128, 10, 13].repeat(32 * 1024)
    );
    assert_eq!(
        fs::read_to_string(target.join("live/SKILL.md")).unwrap(),
        "editable"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(target.join("demo/run"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0o111
        );
        assert_eq!(
            fs::read_link(target.join("demo")).unwrap(),
            fs::canonicalize(&cold).unwrap().join("skills/demo")
        );
    }
    assert_eq!(tree(&moved), expected);
    read_only(&fixture.config, false);
    fs::write(local.join("SKILL.md"), "changed live").unwrap();
    assert_eq!(
        fs::read_to_string(target.join("live/SKILL.md")).unwrap(),
        "changed live"
    );
    success(fixture.offline(&cold, &moved).output().unwrap());
    read_only(&moved, false);
    fs::remove_dir_all(moved).unwrap();
    assert_eq!(
        fs::read_to_string(target.join("demo/SKILL.md")).unwrap(),
        "remote\n"
    );
    assert_eq!(lock, fs::read(fixture.config.join("lock.toml")).unwrap());
}

#[test]
fn offline_bundle_rejects_mismatched_inputs_and_missing_or_corrupt_objects() {
    let fixture = Fixture::new();
    let bundle = fixture.build("bundle");
    let target = fixture.target();
    let cold = fixture.temp.path().join("cold");
    let config = fs::read_to_string(fixture.config.join("config.toml")).unwrap();
    let lock = fs::read_to_string(fixture.config.join("lock.toml")).unwrap();
    fs::write(
        fixture.config.join("config.toml"),
        config.replace("path = \"skills/demo\"", "path = \"other\""),
    )
    .unwrap();
    failure(
        fixture.offline(&cold, &bundle).output().unwrap(),
        "bundle does not match",
    );
    assert!(!target.exists());
    fs::write(fixture.config.join("config.toml"), &config).unwrap();
    let parsed: toml::Value = toml::from_str(&lock).unwrap();
    let revision = parsed["sources"]["origin"]["revision"].as_str().unwrap();
    fs::write(
        fixture.config.join("lock.toml"),
        lock.replace(revision, &"0".repeat(revision.len())),
    )
    .unwrap();
    failure(
        fixture.offline(&cold, &bundle).output().unwrap(),
        "bundle does not match",
    );
    fs::write(fixture.config.join("lock.toml"), &lock).unwrap();
    fs::write(
        fixture.config.join("config.toml"),
        config.replace("ref = \"main\"", "ref = \"different\""),
    )
    .unwrap();
    failure(
        fixture.offline(&cold, &bundle).output().unwrap(),
        "does not match configuration",
    );
    fs::write(fixture.config.join("config.toml"), &config).unwrap();
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(bundle.join("bundle.toml")).unwrap()).unwrap();
    let hash = manifest["sources"]["origin"]["files"]["skills/demo/binary"]["sha256"]
        .as_str()
        .unwrap();
    let object = bundle.join("objects").join(hash);
    let contents = fs::read(&object).unwrap();
    fs::remove_file(&object).unwrap();
    failure(
        fixture.offline(&cold, &bundle).output().unwrap(),
        "missing bundle object",
    );
    fs::write(&object, &contents).unwrap();
    success(fixture.offline(&cold, &bundle).output().unwrap());
    let mut corrupt = contents.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&object, corrupt).unwrap();
    failure(
        fixture.offline(&cold, &bundle).output().unwrap(),
        "integrity check failed",
    );
    assert_eq!(
        fs::read_to_string(target.join("demo/SKILL.md")).unwrap(),
        "remote\n"
    );
    assert!(!fixture.temp.path().join("process.log").exists());
}

#[test]
fn offline_deployment_preserves_collision_and_cleanup_barriers() {
    let fixture = Fixture::new();
    let bundle = fixture.build("bundle");
    let target = fixture.target();
    fs::create_dir(&target).unwrap();
    fs::write(target.join("foreign-keep"), "unmanaged").unwrap();
    success(fixture.offline(&fixture.data, &bundle).output().unwrap());
    fixture.configure(
        &format!(
            "targets = [{}]\n",
            toml::Value::String(target.to_string_lossy().into_owned())
        ),
        "[skills.stale]\nsource = \"local\"\npath = \"${YAASM_CONFIG_DIR}/stale\"\n",
    );
    fs::create_dir(fixture.config.join("stale")).unwrap();
    fs::write(fixture.config.join("stale/SKILL.md"), "stale").unwrap();
    success(fixture.offline(&fixture.data, &bundle).output().unwrap());
    fixture.target();
    fs::rename(target.join("demo"), target.join("old-demo")).unwrap();
    fs::write(target.join("demo"), "foreign").unwrap();
    failure(
        fixture.offline(&fixture.data, &bundle).output().unwrap(),
        "not managed by YAASM",
    );
    assert_eq!(fs::read_to_string(target.join("demo")).unwrap(), "foreign");
    assert!(target.join("stale/SKILL.md").exists());
    assert!(fixture.data.join("skills/stale").exists());
    fs::remove_file(target.join("demo")).unwrap();
    success(fixture.offline(&fixture.data, &bundle).output().unwrap());
    assert!(fs::symlink_metadata(target.join("stale")).is_err());
    assert!(fs::symlink_metadata(target.join("old-demo")).is_err());
    assert!(fs::symlink_metadata(fixture.data.join("skills/stale")).is_err());
    assert_eq!(
        fs::read_to_string(target.join("demo/SKILL.md")).unwrap(),
        "remote\n"
    );
    assert_eq!(
        fs::read_to_string(target.join("foreign-keep")).unwrap(),
        "unmanaged"
    );
}

#[test]
fn bundle_preserves_git_symlink_metadata_and_reports_platform_limits() {
    let fixture = Fixture::new();
    let mut child = Command::new("git")
        .arg("-C")
        .arg(&fixture.repository)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"SKILL.md").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let object = String::from_utf8(output.stdout).unwrap();
    git(
        &fixture.repository,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{},skills/demo/link", object.trim()),
        ],
    );
    commit(&fixture.repository);
    git(
        &fixture.data.join("repos/origin"),
        &["config", "core.symlinks", "false"],
    );
    success(fixture.command(&["update"]).output().unwrap());
    let bundle = fixture.build("bundle");
    let target = fixture.target();
    let output = fixture.offline(&fixture.data, &bundle).output().unwrap();
    #[cfg(unix)]
    {
        success(output);
        assert_eq!(
            fs::read_link(target.join("demo/link")).unwrap(),
            Path::new("SKILL.md")
        );
        assert_eq!(
            fs::read_to_string(target.join("demo/link")).unwrap(),
            "remote\n"
        );
    }
    #[cfg(windows)]
    {
        failure(output, "cannot be restored on Windows");
        assert!(fs::symlink_metadata(target.join("demo")).is_err());
    }
}

#[test]
fn bundle_build_requires_matching_lock_and_complete_skill_content() {
    let fixture = Fixture::new();
    let output = fixture.temp.path().join("output");
    let config = fs::read_to_string(fixture.config.join("config.toml")).unwrap();
    fs::write(
        fixture.config.join("config.toml"),
        format!("{config}\n[skills.broken]\nsource = \"unknown\"\npath = \"skills/broken\"\n"),
    )
    .unwrap();
    failure(
        fixture.command(&["update"]).output().unwrap(),
        "unknown source `unknown`",
    );
    fs::write(fixture.config.join("config.toml"), &config).unwrap();
    let lock = fs::read(fixture.config.join("lock.toml")).unwrap();
    fs::remove_file(fixture.config.join("lock.toml")).unwrap();
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .output()
            .unwrap(),
        "lockfile has no entry",
    );
    fs::write(fixture.config.join("lock.toml"), lock).unwrap();
    let config = fs::read_to_string(fixture.config.join("config.toml")).unwrap();
    fs::write(
        fixture.config.join("config.toml"),
        config.replace("path = \"skills/demo\"", "path = \"unselected\""),
    )
    .unwrap();
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .output()
            .unwrap(),
        "no regular SKILL.md",
    );
    assert!(!output.exists());
    assert!(!fs::read_dir(fixture.temp.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".yaasm-bundle-")
    }));
    fs::write(fixture.config.join("config.toml"), config).unwrap();
    let bundle = fixture.build("output");
    let before = tree(&bundle);
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&bundle)
            .output()
            .unwrap(),
        "already exists",
    );
    assert_eq!(tree(&bundle), before);
}

#[test]
fn bundle_manifest_errors_and_input_overlap_never_write_to_the_bundle() {
    let fixture = Fixture::new();
    let bundle = fixture.build("bundle");
    fixture.target();
    let original = fs::read_to_string(bundle.join("bundle.toml")).unwrap();
    fs::write(
        bundle.join("bundle.toml"),
        original.replacen("version = 3", "version = 999", 1),
    )
    .unwrap();
    failure(
        fixture.offline(&fixture.data, &bundle).output().unwrap(),
        "unsupported bundle version",
    );
    fs::write(
        bundle.join("bundle.toml"),
        original.replacen("version = 3", "version = 2", 1),
    )
    .unwrap();
    failure(
        fixture.offline(&fixture.data, &bundle).output().unwrap(),
        "unsupported bundle version",
    );
    let mut manifest: toml::Value = toml::from_str(&original).unwrap();
    let files = manifest["sources"]["origin"]["files"]
        .as_table_mut()
        .unwrap();
    let file = files.values().next().unwrap().clone();
    files.insert("../escaped".into(), file);
    fs::write(
        bundle.join("bundle.toml"),
        toml::to_string(&manifest).unwrap(),
    )
    .unwrap();
    failure(
        fixture.offline(&fixture.data, &bundle).output().unwrap(),
        "not portable",
    );
    assert!(!fixture.data.join("escaped").exists());
    fs::write(bundle.join("bundle.toml"), original).unwrap();
    let before = tree(&bundle);
    failure(
        fixture
            .offline(&bundle.join("new-data"), &bundle)
            .output()
            .unwrap(),
        "paths must not be equal or nested",
    );
    assert!(!bundle.join("new-data").exists());
    #[cfg(unix)]
    {
        let alias = fixture.temp.path().join("bundle-alias");
        std::os::unix::fs::symlink(&bundle, &alias).unwrap();
        fixture.configure(
            &format!(
                "targets = [{}]\n",
                toml::Value::String(alias.join("new-target").to_string_lossy().into_owned())
            ),
            "",
        );
        failure(
            fixture.offline(&fixture.data, &bundle).output().unwrap(),
            "paths must not be equal or nested",
        );
        assert!(!bundle.join("new-target").exists());
    }
    assert_eq!(tree(&bundle), before);
}

#[test]
fn damaged_bundle_source_preserves_previous_links_and_deploys_healthy_siblings() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.repository.join("skills/other")).unwrap();
    fs::write(
        fixture.repository.join("skills/other/SKILL.md"),
        "other source",
    )
    .unwrap();
    git(&fixture.repository, &["add", "."]);
    commit(&fixture.repository);
    let target = fixture.temp.path().join("target");
    let targets = format!(
        "targets = [{}]\n",
        toml::Value::String(target.to_string_lossy().into_owned())
    );
    let siblings = format!(
        "[sources.second]\ngit = {}\nref = \"main\"\n[skills.other]\nsource = \"second\"\npath = \"skills/other\"\n[skills.live]\nsource = \"local\"\npath = \"${{YAASM_CONFIG_DIR}}/live\"\n",
        toml::Value::String(fixture.repository.to_string_lossy().into_owned())
    );
    fs::create_dir_all(fixture.config.join("live")).unwrap();
    fs::write(fixture.config.join("live/SKILL.md"), "live source").unwrap();
    fixture.configure(&targets, &siblings);
    success(fixture.command(&["update"]).output().unwrap());
    let bundle = fixture.build("bundle");
    success(fixture.offline(&fixture.data, &bundle).output().unwrap());
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(bundle.join("bundle.toml")).unwrap()).unwrap();
    let hash = manifest["sources"]["origin"]["files"]["skills/demo/SKILL.md"]["sha256"]
        .as_str()
        .unwrap();
    fs::remove_file(bundle.join("objects").join(hash)).unwrap();
    let cold = fixture.temp.path().join("cold-sibling-test");
    failure(
        fixture.offline(&fixture.data, &bundle).output().unwrap(),
        "missing bundle object",
    );
    assert_eq!(
        fs::read_to_string(target.join("demo/SKILL.md")).unwrap(),
        "remote\n"
    );
    let cold_target = fixture.temp.path().join("cold-target");
    fixture.configure(
        &format!(
            "targets = [{}]\n",
            toml::Value::String(cold_target.to_string_lossy().into_owned())
        ),
        &siblings,
    );
    failure(
        fixture.offline(&cold, &bundle).output().unwrap(),
        "missing bundle object",
    );
    assert_eq!(
        fs::read_to_string(cold_target.join("other/SKILL.md")).unwrap(),
        "other source"
    );
    assert_eq!(
        fs::read_to_string(cold_target.join("live/SKILL.md")).unwrap(),
        "live source"
    );
    assert!(fs::symlink_metadata(cold_target.join("demo")).is_err());
    assert!(!fixture.temp.path().join("process.log").exists());
}

#[cfg(unix)]
#[test]
fn filesystem_aliases_cannot_follow_a_restored_symlink_out_of_staging() {
    use sha2::{Digest, Sha256};

    let fixture = Fixture::new();
    let bundle = fixture.build("bundle");
    fixture.target();
    let outside = fixture.temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let target = outside.to_str().unwrap().as_bytes();
    let hash = hex::encode(Sha256::digest(target));
    fs::write(bundle.join("objects").join(&hash), target).unwrap();
    let mut manifest: toml::Value =
        toml::from_str(&fs::read_to_string(bundle.join("bundle.toml")).unwrap()).unwrap();
    let files = manifest["sources"]["origin"]["files"]
        .as_table_mut()
        .unwrap();
    let regular = files["skills/demo/SKILL.md"].clone();
    let symlink = toml::from_str(&format!("kind = \"symlink\"\nsha256 = \"{hash}\"\n")).unwrap();
    // The decomposed spelling sorts first. On a normalization-insensitive
    // filesystem the later composed parent names the restored symlink.
    files.insert("skills/demo/e\u{301}".into(), symlink);
    files.insert("skills/demo/é/escaped".into(), regular);
    fs::write(
        bundle.join("bundle.toml"),
        toml::to_string(&manifest).unwrap(),
    )
    .unwrap();
    let output = fixture.offline(&fixture.data, &bundle).output().unwrap();
    if !output.status.success() {
        failure(output, "bundle parent is not a directory");
    }
    assert!(!outside.join("escaped").exists());
}

fn offline_command(temp: &Path, config: &Path, data: &Path, args: &[&str]) -> Command {
    let bin = temp.join("offline-bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    for program in ["git", "gh"] {
        use std::os::unix::fs::PermissionsExt;
        let path = bin.join(program);
        fs::write(
            &path,
            "#!/bin/sh\nprintf attempted >> \"$YAASM_PROCESS_LOG\"\nexit 99\n",
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cmd = command(config, data, args);
    cmd.env("PATH", &bin)
        .env("YAASM_PROCESS_LOG", temp.join("offline-process.log"));
    cmd
}

#[test]
fn bundle_from_source_trees_runs_offline_and_matches_git_bundle() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.repository.join("collection/alpha")).unwrap();
    fs::write(
        fixture.repository.join("collection/alpha/SKILL.md"),
        "alpha\n",
    )
    .unwrap();
    fs::create_dir_all(fixture.repository.join("collection/draft-skip")).unwrap();
    fs::write(
        fixture.repository.join("collection/draft-skip/SKILL.md"),
        "draft\n",
    )
    .unwrap();
    fs::create_dir_all(fixture.repository.join("unselected-dir")).unwrap();
    fs::write(
        fixture.repository.join("unselected-dir/secret.txt"),
        "do not traverse\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            fixture.repository.join("skills/demo/run"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::os::unix::fs::symlink("SKILL.md", fixture.repository.join("skills/demo/link"))
            .unwrap();
        std::os::unix::fs::symlink(
            "../../unselected-dir",
            fixture.repository.join("skills/demo/dir-link"),
        )
        .unwrap();
        fs::create_dir_all(fixture.repository.join("collection/symlink-manifest")).unwrap();
        std::os::unix::fs::symlink(
            "../alpha/SKILL.md",
            fixture
                .repository
                .join("collection/symlink-manifest/SKILL.md"),
        )
        .unwrap();
    }
    git(&fixture.repository, &["add", "."]);
    commit(&fixture.repository);

    let config_extra = "[[collections]]\nsource = \"origin\"\npaths = [\"collection/*\", \"!collection/draft-*\"]\n";
    fixture.configure("targets = [\"${YAASM_TEST_MISSING}\"]\n", config_extra);
    success(fixture.command(&["update"]).output().unwrap());

    let git_bundle = fixture.build("git-bundle");
    fs::remove_file(fixture.config.join(".process.lock")).unwrap();

    // Passing the checked-out repository (which includes a top-level `.git`)
    // as a read-only `--source-tree` must run strictly offline without Git.
    let tree_bundle = fixture.temp.path().join("tree-bundle");
    let cold_data = fixture.temp.path().join("cold-tree-builder");
    read_only(&fixture.config, true);
    success(
        offline_command(
            fixture.temp.path(),
            &fixture.config,
            &cold_data,
            &["bundle", "--output"],
        )
        .arg(&tree_bundle)
        .arg("--source-tree")
        .arg(format!("origin={}", fixture.repository.display()))
        .env_remove("HOME")
        .output()
        .unwrap(),
    );
    read_only(&fixture.config, false);
    assert!(!fixture.temp.path().join("offline-process.log").exists());

    #[cfg(unix)]
    assert_eq!(tree(&tree_bundle), tree(&git_bundle));

    #[cfg(windows)]
    {
        let manifest: toml::Value =
            toml::from_str(&fs::read_to_string(tree_bundle.join("bundle.toml")).unwrap()).unwrap();
        assert_eq!(
            manifest["skills"]["alpha"]["path"].as_str(),
            Some("collection/alpha")
        );
        assert!(manifest["skills"].get("draft-skip").is_none());
        let git_manifest: toml::Value =
            toml::from_str(&fs::read_to_string(git_bundle.join("bundle.toml")).unwrap()).unwrap();
        assert_eq!(
            manifest["sources"]["origin"]["locked"],
            git_manifest["sources"]["origin"]["locked"]
        );
        assert_eq!(
            manifest["sources"]["origin"]["files"]["skills/demo/binary"]["sha256"],
            git_manifest["sources"]["origin"]["files"]["skills/demo/binary"]["sha256"]
        );
    }

    // Verify the bundle deploys offline and preserves executable bits and symlinks.
    let target = fixture.temp.path().join("target");
    fixture.configure(
        &format!(
            "targets = [{}]\n",
            toml::Value::String(target.to_string_lossy().into_owned())
        ),
        config_extra,
    );
    let deploy_data = fixture.temp.path().join("deploy-data");
    let deploy_output = fixture
        .offline(&deploy_data, &tree_bundle)
        .output()
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        success(deploy_output);
        assert_eq!(
            fs::read_to_string(target.join("alpha/SKILL.md")).unwrap(),
            "alpha\n"
        );
        assert!(!target.join("draft-skip").exists());
        assert!(!target.join("symlink-manifest").exists());
        assert_eq!(
            fs::metadata(target.join("demo/run"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0o111
        );
        assert_eq!(
            fs::read_link(target.join("demo/link")).unwrap(),
            Path::new("SKILL.md")
        );
        assert_eq!(
            fs::read_link(target.join("demo/dir-link")).unwrap(),
            Path::new("../../unselected-dir")
        );
    }
    #[cfg(windows)]
    {
        success(deploy_output);
        assert_eq!(
            fs::read_to_string(target.join("alpha/SKILL.md")).unwrap(),
            "alpha\n"
        );
        assert!(!target.join("draft-skip").exists());
    }

    // Also verify partial overrides: one source from `--source-tree`, a sibling via Git.
    let sibling_repo = fixture.temp.path().join("sibling-repo");
    fs::create_dir_all(sibling_repo.join("skills/other")).unwrap();
    git(&sibling_repo, &["init", "-b", "main"]);
    fs::write(sibling_repo.join("skills/other/SKILL.md"), "sibling\n").unwrap();
    git(&sibling_repo, &["add", "."]);
    commit(&sibling_repo);
    fixture.configure(
        "targets = []\n",
        &format!(
            "{config_extra}[sources.second]\ngit = {}\nref = \"main\"\n[skills.other]\nsource = \"second\"\npath = \"skills/other\"\n",
            toml::Value::String(sibling_repo.to_string_lossy().into_owned())
        ),
    );
    success(fixture.command(&["update"]).output().unwrap());
    let hybrid_bundle = fixture.temp.path().join("hybrid-bundle");
    success(
        fixture
            .command(&["bundle", "--output"])
            .arg(&hybrid_bundle)
            .arg("--source-tree")
            .arg(format!("origin={}", fixture.repository.display()))
            .output()
            .unwrap(),
    );
    let hybrid_manifest: toml::Value =
        toml::from_str(&fs::read_to_string(hybrid_bundle.join("bundle.toml")).unwrap()).unwrap();
    assert_eq!(
        hybrid_manifest["skills"]["other"]["source"].as_str(),
        Some("second")
    );
}

#[test]
fn bundle_source_tree_validates_inputs_and_rejects_nested_git_and_symlink_escapes() {
    let fixture = Fixture::new();
    let output = fixture.temp.path().join("out-bundle");

    // Malformed CLI syntax -> exit code 2.
    for bad in ["missing-equals", "=/tmp", "origin="] {
        let result = fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .arg("--source-tree")
            .arg(bad)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(2),
            "expected usage error for `{bad}`, stderr: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    // Unknown and reserved `local` source names.
    for bad_name in ["unknown", "local"] {
        failure(
            fixture
                .command(&["bundle", "--output"])
                .arg(&output)
                .arg("--source-tree")
                .arg(format!("{bad_name}={}", fixture.repository.display()))
                .output()
                .unwrap(),
            "unknown or local source",
        );
    }

    // Duplicate `--source-tree` for the same source.
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .arg("--source-tree")
            .arg(format!("origin={}", fixture.repository.display()))
            .arg("--source-tree")
            .arg(format!("origin={}", fixture.repository.display()))
            .output()
            .unwrap(),
        "duplicate --source-tree",
    );

    // Parent components `..` rejected.
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .arg("--source-tree")
            .arg("origin=../repository")
            .output()
            .unwrap(),
        "`..`",
    );

    // Non-directory path rejected.
    let file_path = fixture.temp.path().join("not-a-dir");
    fs::write(&file_path, "plain file").unwrap();
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .arg("--source-tree")
            .arg(format!("origin={}", file_path.display()))
            .output()
            .unwrap(),
        "not a directory",
    );

    // Overlap with `--output` and `--data-dir` rejected.
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(fixture.repository.join("nested-output"))
            .arg("--source-tree")
            .arg(format!("origin={}", fixture.repository.display()))
            .output()
            .unwrap(),
        "paths must not be equal or nested",
    );
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .arg("--source-tree")
            .arg(format!("origin={}", fixture.data.display()))
            .output()
            .unwrap(),
        "paths must not be equal or nested",
    );

    // An overlapping source tree under `data/.staging` must be rejected before
    // `clean_staging` runs, leaving its contents intact.
    let staged_tree = fixture.data.join(".staging/precious");
    fs::create_dir_all(staged_tree.join("skills/demo")).unwrap();
    fs::write(staged_tree.join("skills/demo/SKILL.md"), "keep me\n").unwrap();
    failure(
        fixture
            .command(&["bundle", "--output"])
            .arg(&output)
            .arg("--source-tree")
            .arg(format!("origin={}", staged_tree.display()))
            .output()
            .unwrap(),
        "paths must not be equal or nested",
    );
    assert_eq!(
        fs::read_to_string(staged_tree.join("skills/demo/SKILL.md")).unwrap(),
        "keep me\n"
    );

    // Nested `.git` inside a selected skill directory is rejected.
    let nested_git_tree = fixture.temp.path().join("nested-git-tree");
    fs::create_dir_all(nested_git_tree.join("skills/demo/sub/.git")).unwrap();
    fs::write(nested_git_tree.join("skills/demo/SKILL.md"), "demo\n").unwrap();
    failure(
        offline_command(
            fixture.temp.path(),
            &fixture.config,
            &fixture.data,
            &["bundle", "--output"],
        )
        .arg(&output)
        .arg("--source-tree")
        .arg(format!("origin={}", nested_git_tree.display()))
        .output()
        .unwrap(),
        "unsupported `.git` entry",
    );
    assert!(!output.exists());

    // Root skill (`path = "."`) ignores top-level `.git` but rejects nested `.git`.
    let root_config = fixture.temp.path().join("root-config");
    let root_tree = fixture.temp.path().join("root-tree");
    fs::create_dir_all(&root_config).unwrap();
    fs::create_dir_all(root_tree.join(".git")).unwrap();
    fs::write(root_tree.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(root_tree.join("SKILL.md"), "root skill\n").unwrap();
    fs::copy(
        fixture.config.join("lock.toml"),
        root_config.join("lock.toml"),
    )
    .unwrap();
    let base_config = fs::read_to_string(fixture.config.join("config.toml")).unwrap();
    fs::write(
        root_config.join("config.toml"),
        base_config.replace("path = \"skills/demo\"", "path = \".\""),
    )
    .unwrap();
    let root_bundle = fixture.temp.path().join("root-bundle");
    read_only(&root_tree, true);
    success(
        offline_command(
            fixture.temp.path(),
            &root_config,
            &fixture.data,
            &["bundle", "--output"],
        )
        .arg(&root_bundle)
        .arg("--source-tree")
        .arg(format!("origin={}", root_tree.display()))
        .output()
        .unwrap(),
    );
    read_only(&root_tree, false);
    let root_manifest: toml::Value =
        toml::from_str(&fs::read_to_string(root_bundle.join("bundle.toml")).unwrap()).unwrap();
    let root_files = root_manifest["sources"]["origin"]["files"]
        .as_table()
        .unwrap();
    assert!(root_files.contains_key("SKILL.md"));
    assert!(!root_files.keys().any(|k| k.starts_with(".git")));

    #[cfg(unix)]
    {
        // Intermediate symlink cannot escape the source tree.
        let outside = fixture.temp.path().join("outside-skills");
        fs::create_dir_all(outside.join("demo")).unwrap();
        fs::write(outside.join("demo/SKILL.md"), "escaped\n").unwrap();
        let escape_tree = fixture.temp.path().join("escape-tree");
        fs::create_dir_all(&escape_tree).unwrap();
        std::os::unix::fs::symlink(&outside, escape_tree.join("skills")).unwrap();
        failure(
            offline_command(
                fixture.temp.path(),
                &fixture.config,
                &fixture.data,
                &["bundle", "--output"],
            )
            .arg(&output)
            .arg("--source-tree")
            .arg(format!("origin={}", escape_tree.display()))
            .output()
            .unwrap(),
            "no regular SKILL.md",
        );

        // Symlinked SKILL.md is rejected.
        let symlink_skill_tree = fixture.temp.path().join("symlink-skill-tree");
        fs::create_dir_all(symlink_skill_tree.join("skills/demo")).unwrap();
        fs::write(symlink_skill_tree.join("skills/demo/real.md"), "body\n").unwrap();
        std::os::unix::fs::symlink("real.md", symlink_skill_tree.join("skills/demo/SKILL.md"))
            .unwrap();
        failure(
            offline_command(
                fixture.temp.path(),
                &fixture.config,
                &fixture.data,
                &["bundle", "--output"],
            )
            .arg(&output)
            .arg("--source-tree")
            .arg(format!("origin={}", symlink_skill_tree.display()))
            .output()
            .unwrap(),
            "no regular SKILL.md",
        );
    }
}

#[test]
fn split_bundles_build_identically_from_source_flag_or_sliced_config_and_deploy_offline() {
    let temp = tempfile::tempdir().unwrap();
    let alpha_repo = temp.path().join("alpha-repo");
    let beta_repo = temp.path().join("beta-repo");
    let local_skill = temp.path().join("local-skill");
    let config = temp.path().join("config");
    let build_data = temp.path().join("build-data");
    let deploy_data = temp.path().join("deploy-data");
    let target = temp.path().join("target");

    fs::create_dir_all(alpha_repo.join("skills/one")).unwrap();
    git(&alpha_repo, &["init", "-b", "main"]);
    git(&alpha_repo, &["config", "core.autocrlf", "false"]);
    fs::write(alpha_repo.join("skills/one/SKILL.md"), "alpha v1\n").unwrap();
    git(&alpha_repo, &["add", "."]);
    commit(&alpha_repo);

    fs::create_dir_all(beta_repo.join("collection/two")).unwrap();
    git(&beta_repo, &["init", "-b", "main"]);
    git(&beta_repo, &["config", "core.autocrlf", "false"]);
    fs::write(beta_repo.join("collection/two/SKILL.md"), "beta v1\n").unwrap();
    git(&beta_repo, &["add", "."]);
    commit(&beta_repo);

    fs::create_dir_all(&local_skill).unwrap();
    fs::write(local_skill.join("SKILL.md"), "local\n").unwrap();

    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("config.toml"),
        format!(
            "version = 1\ntargets = [{}]\n\
             [sources.alpha]\ngit = {}\nref = \"main\"\n\
             [sources.beta]\ngit = {}\nref = \"main\"\n\
             [skills.one]\nsource = \"alpha\"\npath = \"skills/one\"\n\
             [[collections]]\nsource = \"beta\"\npaths = [\"collection/*\"]\n\
             [skills.live]\nsource = \"local\"\npath = {}\n",
            toml::Value::String(target.to_string_lossy().into_owned()),
            toml::Value::String(alpha_repo.to_string_lossy().into_owned()),
            toml::Value::String(beta_repo.to_string_lossy().into_owned()),
            toml::Value::String(local_skill.to_string_lossy().into_owned()),
        ),
    )
    .unwrap();
    success(command(&config, &build_data, &["update"]).output().unwrap());

    // Build split bundles using `--source` from the full configuration.
    let bundle_alpha = temp.path().join("bundle-alpha");
    let bundle_beta = temp.path().join("bundle-beta");
    success(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bundle_alpha)
            .args(["--source", "alpha"])
            .output()
            .unwrap(),
    );
    success(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bundle_beta)
            .args(["--source", "beta"])
            .output()
            .unwrap(),
    );

    // Building `alpha` from a single-source sliced config + lockfile + `--source-tree`
    // must produce byte-for-byte identical bundle contents.
    let full_lock: toml::Value =
        toml::from_str(&fs::read_to_string(config.join("lock.toml")).unwrap()).unwrap();
    let mut sliced_lock = toml::map::Map::new();
    sliced_lock.insert("version".into(), toml::Value::Integer(1));
    let mut sliced_sources = toml::map::Map::new();
    sliced_sources.insert("alpha".into(), full_lock["sources"]["alpha"].clone());
    sliced_lock.insert("sources".into(), toml::Value::Table(sliced_sources));

    let sliced_config = temp.path().join("sliced-alpha-config");
    fs::create_dir_all(&sliced_config).unwrap();
    fs::write(
        sliced_config.join("config.toml"),
        format!(
            "version = 1\ntargets = []\n\
             [sources.alpha]\ngit = {}\nref = \"main\"\n\
             [skills.one]\nsource = \"alpha\"\npath = \"skills/one\"\n",
            toml::Value::String(alpha_repo.to_string_lossy().into_owned()),
        ),
    )
    .unwrap();
    fs::write(
        sliced_config.join("lock.toml"),
        toml::to_string_pretty(&toml::Value::Table(sliced_lock)).unwrap(),
    )
    .unwrap();
    let bundle_alpha_sliced = temp.path().join("bundle-alpha-sliced");
    success(
        offline_command(
            temp.path(),
            &sliced_config,
            &temp.path().join("sliced-data"),
            &["bundle", "--output"],
        )
        .arg(&bundle_alpha_sliced)
        .arg("--source-tree")
        .arg(format!("alpha={}", alpha_repo.display()))
        .output()
        .unwrap(),
    );
    assert_eq!(tree(&bundle_alpha), tree(&bundle_alpha_sliced));

    // Deploy both split bundles strictly offline.
    success(
        offline_command(temp.path(), &config, &deploy_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha_sliced)
            .arg("--bundle")
            .arg(&bundle_beta)
            .output()
            .unwrap(),
    );
    assert!(!temp.path().join("process.log").exists());
    assert_eq!(
        fs::read_to_string(target.join("one/SKILL.md")).unwrap(),
        "alpha v1\n"
    );
    assert_eq!(
        fs::read_to_string(target.join("two/SKILL.md")).unwrap(),
        "beta v1\n"
    );
    assert_eq!(
        fs::read_to_string(target.join("live/SKILL.md")).unwrap(),
        "local\n"
    );

    // Update only `beta`, rebuild only `bundle-beta`, and reuse the unchanged `bundle-alpha`.
    fs::write(beta_repo.join("collection/two/SKILL.md"), "beta v2\n").unwrap();
    git(&beta_repo, &["add", "."]);
    commit(&beta_repo);
    success(
        command(&config, &build_data, &["update", "beta"])
            .output()
            .unwrap(),
    );
    let bundle_beta_v2 = temp.path().join("bundle-beta-v2");
    success(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bundle_beta_v2)
            .args(["--source", "beta"])
            .output()
            .unwrap(),
    );
    success(
        offline_command(temp.path(), &config, &deploy_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .arg("--bundle")
            .arg(&bundle_beta_v2)
            .output()
            .unwrap(),
    );
    assert_eq!(
        fs::read_to_string(target.join("one/SKILL.md")).unwrap(),
        "alpha v1\n"
    );
    assert_eq!(
        fs::read_to_string(target.join("two/SKILL.md")).unwrap(),
        "beta v2\n"
    );

    // Corrupting an object in one bundle isolates failure to that source while the sibling deploys.
    let beta_manifest: toml::Value =
        toml::from_str(&fs::read_to_string(bundle_beta_v2.join("bundle.toml")).unwrap()).unwrap();
    let beta_sha = beta_manifest["sources"]["beta"]["files"]["collection/two/SKILL.md"]["sha256"]
        .as_str()
        .unwrap();
    fs::write(bundle_beta_v2.join("objects").join(beta_sha), "corrupt\n").unwrap();
    let isolated_data = temp.path().join("isolated-data");
    failure(
        offline_command(temp.path(), &config, &isolated_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .arg("--bundle")
            .arg(&bundle_beta_v2)
            .output()
            .unwrap(),
        "bundle integrity check failed",
    );
    assert_eq!(
        fs::read_to_string(isolated_data.join("skills/one/SKILL.md")).unwrap(),
        "alpha v1\n"
    );
    assert!(!isolated_data.join("skills/two").exists());
}

#[test]
fn split_bundles_reject_mismatches_conflicts_duplicates_and_invalid_source_flags() {
    let temp = tempfile::tempdir().unwrap();
    let alpha_repo = temp.path().join("alpha-repo");
    let beta_repo = temp.path().join("beta-repo");
    let config = temp.path().join("config");
    let build_data = temp.path().join("build-data");
    let deploy_data = temp.path().join("deploy-data");
    let target = temp.path().join("target");

    fs::create_dir_all(alpha_repo.join("collection/Shared")).unwrap();
    git(&alpha_repo, &["init", "-b", "main"]);
    git(&alpha_repo, &["config", "core.autocrlf", "false"]);
    fs::write(alpha_repo.join("collection/Shared/SKILL.md"), "alpha\n").unwrap();
    git(&alpha_repo, &["add", "."]);
    commit(&alpha_repo);

    fs::create_dir_all(beta_repo.join("collection/other")).unwrap();
    git(&beta_repo, &["init", "-b", "main"]);
    git(&beta_repo, &["config", "core.autocrlf", "false"]);
    fs::write(beta_repo.join("collection/other/SKILL.md"), "beta\n").unwrap();
    git(&beta_repo, &["add", "."]);
    commit(&beta_repo);

    fs::create_dir_all(&config).unwrap();
    let write_config = |beta_rule: &str| {
        fs::write(
            config.join("config.toml"),
            format!(
                "version = 1\ntargets = [{}]\n\
                 [sources.alpha]\ngit = {}\nref = \"main\"\n\
                 [sources.beta]\ngit = {}\nref = \"main\"\n\
                 [[collections]]\nsource = \"alpha\"\npaths = [\"collection/*\"]\n\
                 [[collections]]\nsource = \"beta\"\npaths = [{}]\n",
                toml::Value::String(target.to_string_lossy().into_owned()),
                toml::Value::String(alpha_repo.to_string_lossy().into_owned()),
                toml::Value::String(beta_repo.to_string_lossy().into_owned()),
                toml::Value::String(beta_rule.to_owned()),
            ),
        )
        .unwrap();
    };
    write_config("collection/*");
    success(command(&config, &build_data, &["update"]).output().unwrap());

    // Invalid `--source` combinations fail before creating output.
    let bad_output = temp.path().join("bad-bundle");
    failure(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bad_output)
            .args(["--source", "missing"])
            .output()
            .unwrap(),
        "unknown or local source `missing` for --source",
    );
    failure(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bad_output)
            .args(["--source", "local"])
            .output()
            .unwrap(),
        "unknown or local source `local` for --source",
    );
    failure(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bad_output)
            .args(["--source", "alpha", "--source", "alpha"])
            .output()
            .unwrap(),
        "duplicate --source `alpha`",
    );
    failure(
        command(&config, &build_data, &["bundle", "--output"])
            .arg(&bad_output)
            .args(["--source", "alpha", "--source-tree"])
            .arg(format!("beta={}", beta_repo.display()))
            .output()
            .unwrap(),
        "source `beta` for --source-tree is not selected by --source",
    );
    assert!(!bad_output.exists());

    let bundle_alpha = temp.path().join("bundle-alpha");
    let bundle_alpha_copy = temp.path().join("bundle-alpha-copy");
    let bundle_beta = temp.path().join("bundle-beta");
    for (out, src) in [
        (&bundle_alpha, "alpha"),
        (&bundle_alpha_copy, "alpha"),
        (&bundle_beta, "beta"),
    ] {
        success(
            command(&config, &build_data, &["bundle", "--output"])
                .arg(out)
                .args(["--source", src])
                .output()
                .unwrap(),
        );
    }

    // Missing source bundle fails globally.
    failure(
        offline_command(temp.path(), &config, &deploy_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .output()
            .unwrap(),
        "bundle does not match remote configuration and lockfile",
    );

    // Passing the same bundle path twice fails overlap check before initializing data dir.
    let fresh_data = temp.path().join("fresh-data");
    failure(
        offline_command(temp.path(), &config, &fresh_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .arg("--bundle")
            .arg(&bundle_alpha)
            .output()
            .unwrap(),
        "paths must not be equal or nested",
    );
    assert!(!fresh_data.exists());

    // Two distinct bundles providing the same source fail with duplicate source error.
    failure(
        offline_command(temp.path(), &config, &deploy_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .arg("--bundle")
            .arg(&bundle_alpha_copy)
            .arg("--bundle")
            .arg(&bundle_beta)
            .output()
            .unwrap(),
        "duplicate bundle source `alpha`",
    );

    // Changing one source's selection invalidates its bundle's per-source selection fingerprint.
    write_config("collection/other");
    failure(
        offline_command(temp.path(), &config, &deploy_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .arg("--bundle")
            .arg(&bundle_beta)
            .output()
            .unwrap(),
        "bundle does not match remote configuration and lockfile",
    );
    write_config("collection/*");

    // Cross-bundle skill name collision under ASCII case folding stops deployment globally.
    fs::create_dir_all(beta_repo.join("collection/shared")).unwrap();
    fs::write(
        beta_repo.join("collection/shared/SKILL.md"),
        "beta conflict\n",
    )
    .unwrap();
    git(&beta_repo, &["add", "."]);
    commit(&beta_repo);

    // Lock beta independently using a single-source config so both bundles build validly on their own.
    let beta_only_config = temp.path().join("beta-only-config");
    fs::create_dir_all(&beta_only_config).unwrap();
    fs::write(
        beta_only_config.join("config.toml"),
        format!(
            "version = 1\ntargets = []\n\
             [sources.beta]\ngit = {}\nref = \"main\"\n\
             [[collections]]\nsource = \"beta\"\npaths = [\"collection/*\"]\n",
            toml::Value::String(beta_repo.to_string_lossy().into_owned()),
        ),
    )
    .unwrap();
    let beta_only_data = temp.path().join("beta-only-data");
    success(
        command(&beta_only_config, &beta_only_data, &["update"])
            .output()
            .unwrap(),
    );
    let bundle_beta_conflict = temp.path().join("bundle-beta-conflict");
    success(
        command(&beta_only_config, &beta_only_data, &["bundle", "--output"])
            .arg(&bundle_beta_conflict)
            .output()
            .unwrap(),
    );

    // Update the combined lockfile with beta's new revision.
    let mut combined_lock: toml::Value =
        toml::from_str(&fs::read_to_string(config.join("lock.toml")).unwrap()).unwrap();
    let beta_lock: toml::Value =
        toml::from_str(&fs::read_to_string(beta_only_config.join("lock.toml")).unwrap()).unwrap();
    combined_lock["sources"]["beta"] = beta_lock["sources"]["beta"].clone();
    fs::write(
        config.join("lock.toml"),
        toml::to_string_pretty(&combined_lock).unwrap(),
    )
    .unwrap();

    failure(
        offline_command(temp.path(), &config, &deploy_data, &["deploy"])
            .arg("--bundle")
            .arg(&bundle_alpha)
            .arg("--bundle")
            .arg(&bundle_beta_conflict)
            .output()
            .unwrap(),
        "conflicts with",
    );
    assert!(!target.exists());
}
