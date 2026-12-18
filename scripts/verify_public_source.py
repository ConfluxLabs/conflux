#!/usr/bin/env python3
"""Offline preflight for a clean Conflux source repository.

Inspects Git objects directly, including removed files in reachable history.
No checkout, network request, history rewrite, push or visibility change.
Inputs for --private-terms are one literal per line and are never printed.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import tempfile


# These are original assets, reviewed visually and by byte digest. A changed
# image needs a new visual review, including its metadata.
ARTWORK = {
    "desktop/src-tauri/icons/icon.png": "3b9bc90982f0b08bdd747b6c39c44321086b669e48799972e8666e90b7d0579a",
    "docs/images/conflux-network.png": "95b462d0c4c1cb4e0e4997a102b64be2b54310a538d651b84545e8ea2c654544",
}
BLOCKED_DIRS = {".git", "node_modules", "target", ".ssh", ".aws", ".gnupg", "profiles",
                "keychain", ".conflux", "__pycache__", "backups"}
BLOCKED_SUFFIXES = {".log", ".sock", ".patch", ".db", ".key", ".pem", ".p12", ".pfx", ".seed",
                    ".keychain", ".gguf", ".safetensors", ".ext4", ".raw", ".img", ".bundle",
                    ".backup", ".dmg", ".sqlite", ".sqlite3", ".conflux-db", ".zip", ".tar", ".gz"}
SENSITIVE_PATH = re.compile(rb"(?i)(?:/(?:Users|home|Volumes)/[^/\s]+/|[a-z]:\\users\\[^\\]+\\|/private[/]tmp/[^/\s]+/)")
PERSONAL_EMAIL = re.compile(rb"(?i)\b[\w.+-]+@(?:gmail|icloud|hotmail|outlook|yahoo|protonmail)\.[a-z]+\b")
GITHUB_AUTHOR = re.compile(rb"[^\s<>]+@(?:users\.noreply\.github\.com|noreply\.github\.com)\Z", re.I)


def require(value, issue):
    if not value:
        raise ValueError(issue)


def check_text(data, terms):
    lower = data.lower()
    require(not any(term in lower for term in terms), "private term")
    require(not SENSITIVE_PATH.search(data), "machine-specific path")
    require(not PERSONAL_EMAIL.search(data), "personal email")


def check_file(name, mode, data, terms):
    path = PurePosixPath(name)
    require(mode in (b"100644", b"100755"), "symlink or submodule")
    require(not path.is_absolute() and ".." not in path.parts and "\\" not in name and
            all(c.isprintable() for c in name), "unsafe source path")
    require(not BLOCKED_DIRS.intersection(part.lower() for part in path.parts)
            and path.suffix.lower() not in BLOCKED_SUFFIXES
            and path.name not in (".DS_Store", "tools.lock", "pilot.json", "game-preview.json")
            and not path.name.lower().startswith((".env", "id_ed25519", "id_rsa"))
            and not name.endswith((".preview.json", ".private.json", ".local.json")), "local or generated file")
    check_text(name.encode(), terms)
    check_text(data, terms)
    if name in ARTWORK or b"\0" in data:
        require(ARTWORK.get(name) == hashlib.sha256(data).hexdigest(), "unreviewed binary")
    else:
        data.decode("utf-8")
    if name.startswith("examples/") and name.endswith(".json"):
        item = json.loads(data)
        if isinstance(item, dict) and "repos" in item:
            require(item.get("publish") is False and item.get("allowed_providers") == ["local"],
                    "example grants publication or a hosted service")
            for repo in item["repos"]:
                require(repo["revision"] == "0"*40 and
                        repo["remote"] in ("ConfluxLabs/conflux", "local/"+repo["name"]),
                        "project-specific commit or remote")
            require(item.get("toolchains", {}).get("studio", "0"*40) == "0"*40, "project-specific tool pin")


def scan(repository, terms=()):
    root = Path(repository).resolve(strict=True)
    git = shutil.which("git")
    require(git, "Git is required")
    env = dict(PATH=os.environ["PATH"], GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
               GIT_NO_REPLACE_OBJECTS="1", GIT_OPTIONAL_LOCKS="0", GIT_NO_LAZY_FETCH="1",
               GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="")
    def read(*args):
        return subprocess.check_output([git, "--no-pager", "-c", "core.hooksPath=/dev/null",
            "-c", "core.fsmonitor=false", *args], cwd=root, env=env, timeout=90,
            stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    require(read("rev-parse", "--is-shallow-repository").strip() == b"false", "full history required")
    refs = read("for-each-ref", "--format=%(refname) %(objecttype)").splitlines()
    require(refs, "empty repository")
    for ref in refs:
        check_text(ref, terms)
        require(ref.startswith((b"refs/heads/", b"refs/remotes/", b"refs/tags/")),
                "review extra refs separately")
        name, kind = ref.rsplit(b" ", 1)
        if kind == b"tag":
            body = read("cat-file", "tag", name.decode())
            check_text(body, terms)
            require(b"\ntype commit\n" in body, "tag must name a commit")
            tagger = re.search(rb"(?m)^tagger [^\n]*<([^<>]+)> ", body)
            require(tagger and GITHUB_AUTHOR.fullmatch(tagger[1]), "tag author needs privacy review")
        else:
            require(kind == b"commit", "non-commit reference")
    commits = read("rev-list", "--all", "HEAD").decode().splitlines()
    checked = set()
    for revision in commits:
        message = read("cat-file", "commit", revision)
        check_text(message, terms)
        people = re.findall(rb"(?m)^(?:author|committer) [^\n]*<([^<>]+)> ", message.split(b"\n\n", 1)[0])
        require(len(people) == 2 and all(GITHUB_AUTHOR.fullmatch(p) for p in people),
                "commit author or committer needs privacy review")
        entries = read("ls-tree", "-rz", "--full-tree", revision).split(b"\0")
        for entry in filter(None, entries):
            if entry in checked:
                continue
            meta, filename = entry.split(b"\t", 1)
            mode, kind, oid = meta.split()
            require(kind == b"blob", "non-file source entry")
            require(int(read("cat-file", "-s", oid.decode())) <= 2*1024*1024,
                    "oversize file needs manual review")
            try:
                check_file(filename.decode(), mode, read("cat-file", "blob", oid.decode()), terms)
            except (ValueError, UnicodeError, KeyError, TypeError) as error:
                reason = str(error) if type(error) is ValueError else "malformed input"
                raise ValueError(f"{revision[:10]} blob {oid[:10]} needs review ({reason})") from None
            checked.add(entry)
    return {"commits": len(commits), "versions": len(checked), "refs": len(refs)}


def secrets(repository):
    binary = shutil.which("gitleaks")
    require(binary, "Install Gitleaks to run the credential check")
    # Ignore repository-supplied exceptions and log no source content.
    with tempfile.TemporaryDirectory(prefix="cf-scan-") as folder:
        settings = Path(folder)/"rules.toml"
        settings.write_text("[extend]\nuseDefault = true\n")
        ignore = Path(folder)/"empty"
        ignore.touch()
        env = {k: v for k, v in os.environ.items() if k in ("PATH", "TMPDIR", "SystemRoot")}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_NO_REPLACE_OBJECTS="1",
                   GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0", GIT_ALLOW_PROTOCOL="")
        result = subprocess.run([binary, "git", "--no-banner", "--redact", "--no-color",
            "--gitleaks-ignore-path", str(ignore), "--ignore-gitleaks-allow",
            "--config", str(settings), "--log-opts=--all HEAD", str(repository)],
            cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL, timeout=240)
        require(result.returncode == 0, "Gitleaks failed or found possible credentials. Inspect locally with redaction.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository", nargs="?", type=Path, default=Path.cwd())
    parser.add_argument("--private-terms", type=Path, help="Private checklist outside the repository")
    args = parser.parse_args()
    try:
        repo = args.repository.resolve(strict=True)
        terms = set()
        if args.private_terms:
            path = args.private_terms.resolve(strict=True)
            require(not path.is_relative_to(repo), "keep the checklist outside the repository")
            terms = {s.strip().lower() for s in path.read_bytes().splitlines() if s.strip()}
            require(terms, "empty private checklist")
        result = scan(repo, terms)
        secrets(repo)
        print(json.dumps(dict(**result, private_terms=len(terms), credential_scan="passed")))
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.error(str(error) if type(error) is ValueError else "source verification could not finish")


if __name__ == "__main__":
    main()
