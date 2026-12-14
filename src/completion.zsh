if ! (( $+functions[compdef] )); then
    autoload -Uz compinit
    compinit -i -D
fi

_bs() {
    local -a candidates
    candidates=("${(@f)$(bs __complete "${(@Q)words[2,CURRENT-1]}" "${(Q)PREFIX}" 2>/dev/null)}")
    [[ -n $candidates[1] ]] && compadd -- "${candidates[@]}"
}
compdef _bs bs
