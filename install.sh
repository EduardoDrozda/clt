#!/bin/sh
# Instala o CLT (o comando `clt`) em <prefixo>/bin/clt (padrão:
# ~/.local/bin/clt). Há duas formas de usar:
#
# - Direto da internet, sem clonar nada: baixa o binário pronto da versão
#   publicada no GitHub, confere o SHA-256 e instala.
#
#     curl -fsSL https://raw.githubusercontent.com/EduardoDrozda/clt/main/install.sh | sh
#     curl -fsSL …/install.sh | sh -s -- --prefix <dir>
#
# - De dentro do repositório: compila em modo release com o cargo desta
#   máquina.
#
#     ./install.sh                   instala ou atualiza
#     ./install.sh --prefix <dir>    instala em <dir>/bin
#     ./install.sh --uninstall       remove o binário instalado
#
# Não usa sudo, não altera o PATH nem os arquivos de inicialização do shell,
# e não toca nos dados do CLT (~/.clt).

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
Instala o CLT (o comando `clt`).

Uso:
  ./install.sh [--prefix <dir>]              compila e instala (ou atualiza)
  ./install.sh --uninstall [--prefix <dir>]  remove o binário instalado
  ./install.sh --help

Sem clonar o repositório (baixa o binário pronto):
  curl -fsSL https://raw.githubusercontent.com/EduardoDrozda/clt/main/install.sh | sh
  … | sh -s -- --version v0.1.0     uma versão específica
  … | sh -s -- --from-source        baixa o código e compila nesta máquina

O binário vai para <dir>/bin/clt; sem --prefix, para ~/.local/bin/clt.

O que o instalador faz: de dentro do repositório, compila em modo release
com o cargo desta máquina (precisa do Rust e de um compilador C) e copia o
binário; fora dele, baixa o binário da versão publicada, confere o SHA-256
e o instala (sem binário para esta máquina, baixa o código e compila). O
que não faz:
não usa sudo, não altera o PATH nem os arquivos do seu shell, e não toca
nos dados do CLT (~/.clt) nem nas pastas .clt/ dos seus projetos — nem ao
desinstalar.
EOF
}

action=install
prefix=
version=
from_source=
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
        --version)
            [ $# -ge 2 ] || bad "--version pede uma versão (por exemplo, v0.1.0)"
            version=$2
            shift 2
            ;;
        --version=*)
            version=${1#--version=}
            shift
            ;;
        --from-source)
            from_source=1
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

case $version in
    '' | v[0-9]*) ;;
    *) bad "versão inválida: $version (use a forma v0.1.0)" ;;
esac
case $version in
    *[!A-Za-z0-9.+-]*) bad "versão inválida: $version (use a forma v0.1.0)" ;;
esac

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

# De onde vem o código: a pasta deste script, quando ele está no
# repositório. Recebido por `curl … | sh`, não há arquivo nem repositório.
repo=
if [ -f "$0" ]; then
    here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P) ||
        die "não foi possível localizar a pasta do install.sh"
    if [ -f "$here/Cargo.toml" ] && grep -q '^name = "clt"$' "$here/Cargo.toml"; then
        repo=$here
    fi
fi

# Antes de qualquer trabalho: dá para escrever no destino? (Confere a
# primeira pasta do caminho que já existe; nada é criado ainda.)
probe=$bindir
while [ ! -e "$probe" ] && [ "$probe" != / ]; do
    probe=$(dirname -- "$probe")
done
if [ ! -d "$probe" ] || [ ! -w "$probe" ]; then
    die "sem permissão para escrever em $probe: escolha outro lugar com --prefix <dir>"
fi

# Pasta de trabalho do que for baixado; apagada ao sair.
work=
tmp=
cleanup() {
    [ -z "$tmp" ] || rm -f -- "$tmp"
    [ -z "$work" ] || rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

site=${CLT_INSTALL_SITE:-https://github.com/EduardoDrozda/clt}

# Compila o repositório em $1 e deixa o caminho do binário em `built`.
build() {
    rust_min=$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' "$1/Cargo.toml")
    # O cargo: o indicado em CARGO, o do PATH, ou o do rustup (que por
    # padrão fica em ~/.cargo/bin, nem sempre no PATH).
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

    target=${CARGO_TARGET_DIR:-$1/target}
    case $target in
        /*) ;;
        *) target=$1/$target ;;
    esac

    say "Compilando o CLT em modo release (a primeira vez leva alguns minutos)…"
    if ! (cd "$1" && "$cargo" build --release --locked --target-dir "$target"); then
        die "a compilação falhou; nada foi instalado. O CLT precisa do Rust ${rust_min:-recente} ou mais novo (confira com: rustc --version) e de um compilador C (no Ubuntu: sudo apt install build-essential)."
    fi
    built=$target/release/clt
    if [ ! -f "$built" ] || [ ! -x "$built" ]; then
        die "a compilação terminou, mas o binário não está em $built; nada foi instalado"
    fi
}

# Baixa $1 para o arquivo $2, sem mostrar nada além de erro.
fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --proto '=https,file' -o "$2" "$1" 2>/dev/null
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1" 2>/dev/null
    else
        die "nem curl nem wget foram encontrados: instale um deles"
    fi
}

# Baixa o binário pronto da versão publicada e deixa o caminho em `built`.
# Devolve 1, com o motivo em `why`, quando não há binário que sirva aqui.
download() {
    case $(uname -m) in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *)
            why="não há binário pronto para $(uname -m)"
            return 1
            ;;
    esac
    if [ "$system" != Linux ]; then
        why="não há binário pronto para $system"
        return 1
    fi
    asset=clt-$arch-unknown-linux-gnu.tar.gz
    if [ -n "$version" ]; then
        from=$site/releases/download/$version
    else
        from=$site/releases/latest/download
    fi
    say "Baixando o CLT (${version:-última versão}, $arch)…"
    if ! fetch "$from/$asset" "$work/$asset"; then
        why="não foi possível baixar $from/$asset"
        return 1
    fi
    # Sem a soma para conferir, o binário não é instalado.
    fetch "$from/$asset.sha256" "$work/$asset.sha256" ||
        die "o binário foi baixado, mas não a soma SHA-256 dele ($from/$asset.sha256); nada foi instalado"
    command -v sha256sum >/dev/null 2>&1 ||
        die "o sha256sum não foi encontrado: sem conferir o binário, nada é instalado"
    want=$(sed -n '1s/^\([0-9a-fA-F]\{64\}\).*$/\1/p' "$work/$asset.sha256")
    have=$(sha256sum "$work/$asset" | sed -n '1s/^\([0-9a-fA-F]\{64\}\).*$/\1/p')
    if [ -z "$want" ] || [ "$want" != "$have" ]; then
        die "a soma SHA-256 do binário baixado não confere; nada foi instalado"
    fi
    mkdir -p -- "$work/pacote"
    tar -xzf "$work/$asset" -C "$work/pacote" clt 2>/dev/null ||
        die "o pacote baixado não tem o binário clt; nada foi instalado"
    built=$work/pacote/clt
    chmod 755 "$built"
    # Um binário que não roda aqui (biblioteca do sistema mais antiga, por
    # exemplo) não é instalado.
    if ! "$built" --version >/dev/null 2>&1; then
        why="o binário pronto não roda nesta máquina"
        return 1
    fi
}

# Baixa o código (da versão pedida, ou o mais recente) para compilar.
clone() {
    command -v git >/dev/null 2>&1 ||
        die "para compilar o CLT nesta máquina é preciso o git (e o Rust): instale-os e rode de novo"
    say "Baixando o código do CLT…"
    if [ -n "$version" ]; then
        git clone --quiet --depth 1 --branch "$version" "$site" "$work/clt" 2>/dev/null ||
            die "não foi possível baixar a versão $version de $site"
    else
        git clone --quiet --depth 1 "$site" "$work/clt" 2>/dev/null ||
            die "não foi possível baixar o código de $site"
    fi
}

built=
if [ -n "$repo" ] && [ -z "$version" ]; then
    build "$repo"
else
    work=$(mktemp -d "${TMPDIR:-/tmp}/clt-install.XXXXXX") ||
        die "não foi possível criar uma pasta temporária"
    why=
    if [ -n "$from_source" ] || ! download; then
        [ -z "$why" ] || say "Aviso: $why. O CLT será compilado nesta máquina."
        clone
        build "$work/clt"
    fi
fi

# A cópia vai para um arquivo novo, na mesma pasta, e toma o lugar do
# binário com `mv`: um `clt` em execução não é perturbado, e o que houver
# com esse nome (um link, por exemplo) não é escrito — é substituído.
mkdir -p -- "$bindir" || die "não foi possível criar $bindir"
tmp=$bindir/.clt.novo.$$
cp -- "$built" "$tmp" || die "não foi possível copiar o binário para $bindir"
chmod 755 "$tmp"
mv -f -- "$tmp" "$dest" || die "não foi possível gravar $dest"
tmp=

installed=$("$dest" --version 2>/dev/null) ||
    die "instalado em $dest, mas o binário não executou (--version falhou)"
say "Instalado: $dest ($installed)"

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
