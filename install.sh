#!/bin/sh
# Instala o CLT (o comando `clt`) a partir deste repositório.
#
# Compila em modo release com o cargo desta máquina e copia o binário para
# <prefixo>/bin/clt (padrão: ~/.local/bin/clt). Não usa sudo, não baixa nada
# além das dependências que o cargo baixa, não altera o PATH nem os arquivos
# de inicialização do shell, e não toca nos dados do CLT (~/.clt).
#
#   ./install.sh                   instala ou atualiza
#   ./install.sh --prefix <dir>    instala em <dir>/bin
#   ./install.sh --uninstall       remove o binário instalado

set -eu

say() {
    printf '%s\n' "$*"
}

# Erro de execução: nada mais é feito.
die() {
    printf 'install.sh: %s\n' "$*" >&2
    exit 1
}

# Erro de uso: nada foi feito.
bad() {
    printf 'install.sh: %s\n' "$*" >&2
    printf 'Veja: ./install.sh --help\n' >&2
    exit 2
}

usage() {
    cat <<'EOF'
Instala o CLT (o comando `clt`) a partir deste repositório.

Uso:
  ./install.sh [--prefix <dir>]              compila e instala (ou atualiza)
  ./install.sh --uninstall [--prefix <dir>]  remove o binário instalado
  ./install.sh --help

O binário vai para <dir>/bin/clt; sem --prefix, para ~/.local/bin/clt.

O que o instalador faz: compila em modo release com o cargo desta máquina
(precisa do Rust e de um compilador C) e copia o binário. O que não faz:
não usa sudo, não altera o PATH nem os arquivos do seu shell, e não toca
nos dados do CLT (~/.clt) nem nas pastas .clt/ dos seus projetos — nem ao
desinstalar.
EOF
}

action=install
prefix=
while [ $# -gt 0 ]; do
    case $1 in
        --prefix)
            [ $# -ge 2 ] || bad "--prefix pede um diretório"
            [ -n "$2" ] || bad "--prefix pede um diretório"
            prefix=$2
            shift 2
            ;;
        --prefix=*)
            prefix=${1#--prefix=}
            [ -n "$prefix" ] || bad "--prefix pede um diretório"
            shift
            ;;
        --uninstall)
            action=uninstall
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            bad "opção desconhecida: $1"
            ;;
    esac
done

if [ -z "$prefix" ]; then
    [ -n "${HOME:-}" ] || bad "a variável HOME não está definida: use --prefix <dir>"
    prefix=$HOME/.local
fi
case $prefix in
    /*) ;;
    *) bad "o prefixo precisa ser um caminho absoluto: $prefix" ;;
esac
bindir=${prefix%/}/bin
dest=$bindir/clt

# Uma pasta com o nome do binário não é substituída nem removida.
if [ -d "$dest" ] && [ ! -L "$dest" ]; then
    die "$dest é uma pasta: nada foi alterado"
fi

if [ "$action" = uninstall ]; then
    if [ -e "$dest" ] || [ -L "$dest" ]; then
        rm -f -- "$dest" || die "não foi possível remover $dest"
        say "Removido: $dest"
    else
        say "Nada a remover: $dest não existe."
    fi
    say "Os dados do CLT não foram tocados: ~/.clt (ou a pasta de CLT_HOME) e as pastas .clt/ dos seus projetos."
    exit 0
fi

# -- Instalação ---------------------------------------------------------------

system=$(uname -s)
if [ "$system" != Linux ]; then
    say "Aviso: o CLT só foi testado em Linux (inclusive WSL2); este sistema é $system."
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P) ||
    die "não foi possível localizar a pasta do install.sh"
if [ ! -f "$repo/Cargo.toml" ] || ! grep -q '^name = "clt"$' "$repo/Cargo.toml"; then
    die "$repo não é o repositório do CLT (rode o install.sh que está nele)"
fi
rust_min=$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' "$repo/Cargo.toml")

# Antes de compilar: dá para escrever no destino? (Confere a primeira pasta
# do caminho que já existe; nada é criado ainda.)
probe=$bindir
while [ ! -e "$probe" ] && [ "$probe" != / ]; do
    probe=$(dirname -- "$probe")
done
if [ ! -d "$probe" ] || [ ! -w "$probe" ]; then
    die "sem permissão para escrever em $probe: escolha outro lugar com --prefix <dir>"
fi

# O cargo: o indicado em CARGO, o do PATH, ou o do rustup (que por padrão
# fica em ~/.cargo/bin, nem sempre no PATH).
cargo_home=${CARGO_HOME:-${HOME:-}/.cargo}
if [ -n "${CARGO:-}" ]; then
    cargo=$CARGO
elif command -v cargo >/dev/null 2>&1; then
    cargo=cargo
elif [ -x "$cargo_home/bin/cargo" ]; then
    cargo=$cargo_home/bin/cargo
else
    die "o cargo não foi encontrado. O CLT é compilado nesta máquina e precisa do Rust ${rust_min:-recente} ou mais novo: instale-o (https://rustup.rs) e rode ./install.sh de novo."
fi

target=${CARGO_TARGET_DIR:-$repo/target}
case $target in
    /*) ;;
    *) target=$repo/$target ;;
esac

say "Compilando o CLT em modo release (a primeira vez leva alguns minutos)…"
if ! (cd "$repo" && "$cargo" build --release --locked --target-dir "$target"); then
    die "a compilação falhou; nada foi instalado. O CLT precisa do Rust ${rust_min:-recente} ou mais novo (confira com: rustc --version) e de um compilador C (no Ubuntu: sudo apt install build-essential)."
fi
built=$target/release/clt
if [ ! -f "$built" ] || [ ! -x "$built" ]; then
    die "a compilação terminou, mas o binário não está em $built; nada foi instalado"
fi

# A cópia vai para um arquivo novo, na mesma pasta, e toma o lugar do
# binário com `mv`: um `clt` em execução não é perturbado, e o que houver
# com esse nome (um link, por exemplo) não é escrito — é substituído.
mkdir -p -- "$bindir" || die "não foi possível criar $bindir"
tmp=$bindir/.clt.novo.$$
trap 'rm -f -- "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
cp -- "$built" "$tmp" || die "não foi possível copiar o binário para $bindir"
chmod 755 "$tmp"
mv -f -- "$tmp" "$dest" || die "não foi possível gravar $dest"
trap - EXIT HUP INT TERM

version=$("$dest" --version 2>/dev/null) ||
    die "instalado em $dest, mas o binário não executou (--version falhou)"
say "Instalado: $dest ($version)"

first=$(command -v clt 2>/dev/null || true)
if [ -n "$first" ] && [ "$first" -ef "$dest" ]; then
    say "Para abrir: clt"
elif [ -n "$first" ]; then
    say "Atenção: o comando clt do seu PATH é outro arquivo: $first"
    say "Para abrir o que foi instalado agora: $dest"
else
    say "Atenção: $bindir não está no PATH."
    say "Para abrir agora: $dest"
    say "Para usar só \`clt\`, acrescente ao arquivo de inicialização do seu shell (~/.zshrc ou ~/.bashrc):"
    say "    export PATH=\"$bindir:\$PATH\""
fi
