_bs() {
    local candidate quoted word prefix= i
    local -a words=()
    for ((i=1; i<=COMP_CWORD; i++)); do
        word=${COMP_WORDS[i]}
        if (( i < COMP_CWORD )) && [[ $word == --explain && ${COMP_WORDS[i+1]} == = ]]; then
            word+='='
            ((i+=1))
            if (( i < COMP_CWORD )); then
                ((i+=1))
                word+=${COMP_WORDS[i]}
            fi
            if (( i == COMP_CWORD )); then prefix=--explain=; fi
        fi
        words+=("$word")
    done
    COMPREPLY=()
    while IFS= read -r candidate; do
        printf -v quoted '%q' "${candidate#"$prefix"}"
        COMPREPLY+=("$quoted")
    done < <(bs __complete "${words[@]}" 2>/dev/null)
}
complete -F _bs bs
