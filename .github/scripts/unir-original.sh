#!/usr/bin/env bash
# Une la versión $1 del Aeri original con esta rama, tomando como base el
# commit del original que ya contiene (.github/base-original), y deja un commit.
# Ignora los flujos de trabajo del original: el fork solo usa el suyo.
# Si Cargo.lock choca, parte del original y le añade lo que falte. Si choca
# cualquier otro archivo, los muestra y termina con error sin tocar nada.
set -euo pipefail
nueva=$1
base=$(tr -d '[:space:]' < .github/base-original)
[[ $nueva =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Versión no válida: $nueva" >&2; exit 2; }
[[ $base =~ ^[0-9a-f]{40}$ ]] || { echo "Base no válida: $base" >&2; exit 2; }
original=${ORIGINAL:-https://github.com/grapedjuice/ytm-rs.git}
git fetch --quiet --no-tags "$original" "$base"
git fetch --quiet --no-tags "$original" "refs/tags/$nueva"
punta=$(git rev-parse "FETCH_HEAD^{commit}")

# Un commit del original sin sus flujos de trabajo.
sin_flujos() {
  local indice arbol
  indice=$(mktemp -u)
  GIT_INDEX_FILE=$indice git read-tree "$1^{commit}"
  GIT_INDEX_FILE=$indice git rm -rq --cached --ignore-unmatch .github/workflows
  arbol=$(GIT_INDEX_FILE=$indice git write-tree)
  rm -f "$indice"
  git commit-tree "$arbol" -m "$1"
}
antes=$(sin_flujos "$base")
despues=$(sin_flujos "$punta")
cerrojo=
if ! resultado=$(git merge-tree --write-tree --name-only --no-messages --merge-base="$antes" HEAD "$despues"); then
  chocan=$(tail -n +2 <<< "$resultado" | sed '/^$/d' | sort -u)
  if [ "$chocan" != Cargo.lock ]; then
    echo "::error::Aeri $nueva choca con las mejoras; hay que unirlo a mano: $(tr '\n' ' ' <<< "$chocan")" >&2
    exit 1
  fi
  cerrojo=1
fi
git read-tree -m -u HEAD "$(head -n1 <<< "$resultado")"
if [ -n "$cerrojo" ]; then
  git show "$punta:Cargo.lock" > Cargo.lock
  cargo metadata --format-version 1 > /dev/null
fi
echo "$nueva" > .github/version-original
echo "$punta" > .github/base-original
git add Cargo.lock .github/version-original .github/base-original
git commit --quiet -m "Unir Aeri $nueva"
echo "Unida la versión $nueva"
