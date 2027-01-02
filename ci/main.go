// Checks for this repository. Every image is pinned by digest, every download by SHA-256
// and every source by commit.

package main

import (
	"context"
	"fmt"
	"strings"

	"dagger/readme-contract/internal/dagger"
)

const (
	// rust:1.100.1-trixie, which also has git, ps and xz.
	rustImage = "rust:1.100.1-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f"

	// The badge files are compared byte for byte, so the renderer is fixed too.
	shieldcnRepo   = "https://github.com/MChorfa/shieldcn-zig.git"
	shieldcnCommit = "ce0efdc44daaa3da0cdca77fb30b9799228afc60"

	zigVersion = "0.17.1"
)

// Checksums from https://ziglang.org/download/index.json
var zigSHA256 = map[string]string{
	"x86_64":  "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a",
	"aarch64": "a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795",
}

type ReadmeContract struct {
	Source *dagger.Directory
}

func New(
	// +defaultPath="/"
	// +ignore=[".git", "target", "compliance"]
	source *dagger.Directory,
) *ReadmeContract {
	return &ReadmeContract{Source: source}
}

// Lint runs clippy and fails on any warning.
//
// +check
func (m *ReadmeContract) Lint(ctx context.Context) error {
	_, err := m.rust().
		WithExec([]string{"rustup", "component", "add", "clippy"}).
		WithExec([]string{"cargo", "clippy", "--locked", "--all-targets", "--", "-D", "warnings"}).
		Sync(ctx)
	return err
}

// Readme runs every command in readme.yaml, which includes the tests, and fails if the
// committed README, lock or badges are not what that run produces.
//
// +check
func (m *ReadmeContract) Readme(ctx context.Context) error {
	shieldcn, err := m.Shieldcn(ctx)
	if err != nil {
		return err
	}
	_, err = m.rust().
		WithFile("/usr/local/bin/shieldcn", shieldcn).
		// `readme run` copies the files git knows about, so give it a repository.
		WithExec([]string{"git", "init", "-q"}).
		WithExec([]string{"git", "add", "."}).
		WithExec([]string{"cargo", "build", "--release", "--locked"}).
		WithExec([]string{"./target/release/readme", "run"}).
		WithExec([]string{"./target/release/readme", "check"}).
		WithExec([]string{"./target/release/readme", "audit", "README.md"}).
		WithExec([]string{"./target/release/readme", "audit", "docs/adopt.md"}).
		WithExec([]string{"./target/release/readme", "audit", "skills/readme-contract/SKILL.md"}).
		WithExec([]string{"git", "add", "-N", "."}).
		WithExec([]string{"git", "diff", "--exit-code"}).
		Sync(ctx)
	return err
}

// Shieldcn builds the badge renderer from its pinned commit.
func (m *ReadmeContract) Shieldcn(ctx context.Context) (*dagger.File, error) {
	arch, err := engineArch(ctx)
	if err != nil {
		return nil, err
	}
	name := fmt.Sprintf("zig-%s-linux-%s", arch, zigVersion)
	zig := dag.HTTP(
		fmt.Sprintf("https://ziglang.org/download/%s/%s.tar.xz", zigVersion, name),
		dagger.HTTPOpts{Checksum: "sha256:" + zigSHA256[arch]},
	)
	return dag.Container().
		From(rustImage).
		WithMountedFile("/tmp/zig.tar.xz", zig).
		WithExec([]string{"tar", "-xJf", "/tmp/zig.tar.xz", "-C", "/opt"}).
		WithDirectory("/src", dag.Git(shieldcnRepo).Commit(shieldcnCommit).Tree()).
		WithWorkdir("/src").
		WithExec([]string{
			"/opt/" + name + "/zig", "build", "--system", "zig-pkg",
			"-Doptimize=ReleaseSafe", "-Dtarget=" + arch + "-linux-musl",
		}).
		File("zig-out/bin/shieldcn"), nil
}

// rust is the toolchain with the source in place.
func (m *ReadmeContract) rust() *dagger.Container {
	return dag.Container().
		From(rustImage).
		WithMountedCache("/usr/local/cargo/registry", dag.CacheVolume("cargo-registry")).
		// `readme run` removes CARGO_HOME and RUSTUP_HOME, so cargo looks in the home folder.
		WithSymlink("/usr/local/cargo", "/root/.cargo").
		WithSymlink("/usr/local/rustup", "/root/.rustup").
		WithDirectory("/src", m.Source).
		WithWorkdir("/src")
}

func engineArch(ctx context.Context) (string, error) {
	platform, err := dag.DefaultPlatform(ctx)
	if err != nil {
		return "", err
	}
	switch {
	case strings.HasPrefix(string(platform), "linux/amd64"):
		return "x86_64", nil
	case strings.HasPrefix(string(platform), "linux/arm64"):
		return "aarch64", nil
	}
	return "", fmt.Errorf("no Zig checksum for %s", platform)
}
