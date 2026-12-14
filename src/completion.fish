function __bs_complete
    set -l words (commandline -opc)
    set -l prefix (commandline -ct)
    bs __complete $words[2..] "$prefix" 2>/dev/null
end

complete -c bs -f -a '(__bs_complete)'
