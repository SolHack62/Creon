#!/usr/bin/env bash
# Compilation reproductible de recon.exe (Windows, MSVC) : mêmes sources, même chaîne d'outils, mêmes octets.
#
#   scripts/compiler-reproductible.sh <dossier rust des sources> <dossier cible>
#
# - /Brepro : l'éditeur de liens MSVC remplace l'horodatage de l'en-tête PE et des répertoires de débogage par une
#   empreinte du contenu ;
# - --remap-path-prefix : les chemins absolus inscrits dans le binaire (sources du dépôt, dépendances du registre
#   Cargo, fichiers générés du dossier cible) sont réécrits en préfixes fixes, indépendants du poste et du dossier ;
# - --locked --offline : exactement les dépendances de Cargo.lock, rien n'est téléchargé ;
# - -j 2 : deux compilations à la fois, pour la mémoire du poste.
#
# CARGO_ENCODED_RUSTFLAGS (drapeaux séparés par le caractère 0x1f) remplace les drapeaux de .cargo/config.toml : le
# runtime C statique y est donc repris, et un chemin qui contient des espaces reste un seul drapeau. Les deux dossiers
# sont rendus absolus avant tout changement de dossier, pour que le dossier cible réécrit soit bien celui de la
# compilation. Écrit sur la sortie standard le SHA-256 du binaire produit.
set -euo pipefail
# Un CDPATH hérité ferait écrire deux fois le dossier par « cd » et fausserait les chemins absolus
unset CDPATH

if [ "$#" -ne 2 ]; then
    echo "usage : $0 <dossier rust des sources> <dossier cible>" >&2
    exit 1
fi
sources="$(cd "$1" && pwd)"
mkdir -p "$2"
cible="$(cd "$2" && pwd)"
sources_w="$(cygpath -w "$sources")"
cible_w="$(cygpath -w "$cible")"
cargo_w="$(cygpath -w "${CARGO_HOME:-$USERPROFILE/.cargo}")"

sep=$'\x1f'
drapeaux=(
    -C target-feature=+crt-static
    -C link-arg=/Brepro
    "--remap-path-prefix=${sources_w}=/recon"
    "--remap-path-prefix=${cible_w}=/cible"
    "--remap-path-prefix=${cargo_w}=/cargo"
)
CARGO_ENCODED_RUSTFLAGS="$(IFS="$sep"; printf '%s' "${drapeaux[*]}")"
export CARGO_ENCODED_RUSTFLAGS
unset RUSTFLAGS
export CARGO_INCREMENTAL=0

cd "$sources"
cargo build --release -j 2 --offline --locked -p rc-cli --target-dir "$cible" >&2
sha256sum "$cible/release/recon.exe"
