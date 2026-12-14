_bs() {
    local candidate quoted
    COMPREPLY=()
    while IFS= read -r candidate; do
        printf -v quoted '%q' "$candidate"
        COMPREPLY+=("$quoted")
    done < <(bs __complete "${COMP_WORDS[@]:1:COMP_CWORD}" 2>/dev/null)
}
complete -F _bs bs
