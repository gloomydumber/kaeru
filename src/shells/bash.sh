# kaeru (https://github.com/gloomydumber/kaeru) keeps track of this tab, so
# that it can come back after the terminal closes. Your ~/.bashrc loads this
# with: eval "$(kaeru init bash)"

# Everything runs in a function, so that its variables stay local and a
# problem never stops the rest of ~/.bashrc.
__kaeru_init() {
    case $- in
    *i*) ;;
    *) return ;;
    esac
    # Loaded once, also when ~/.bashrc runs again in the same shell.
    [ -n "${__kaeru_cwd_file+set}" ] && return
    __kaeru_cwd_file=
    __kaeru_ask=
    __kaeru_last_cwd=
    local pid=$$ output
    # In Git Bash and other MSYS shells, $$ is not the process id that Windows
    # knows, which /proc/$$/winpid holds.
    if [ -r "/proc/$$/winpid" ]; then
        read -r pid <"/proc/$$/winpid"
    fi
    output=$(command kaeru shell start --pid "$pid")
    # Exit code 3: tabs are waiting, and this tab is the one that asks.
    [ $? -eq 3 ] && __kaeru_ask=1
    # The path is a Windows path on Windows, which MSYS shells also take with
    # forward slashes.
    __kaeru_cwd_file=${output//\\//}
    [ -n "$__kaeru_cwd_file" ] || return
    # Git Bash's pwd -W prints the Windows path, which kaeru needs there.
    if builtin pwd -W >/dev/null 2>&1; then
        __kaeru_pwd='-W'
    else
        __kaeru_pwd='-L'
    fi
    PROMPT_COMMAND="__kaeru_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
}

# Writes the folder to the tab's .cwd file when it changes, and touches the
# file at every prompt, without starting a process. The file's time says when
# the prompt last showed, so that kaeru knows an agent that ran in this tab
# ended.
__kaeru_prompt() {
    # Prompt themes show whether the last command failed, from $?, which
    # this function's own commands would reset.
    local status=$?
    if [ -n "$__kaeru_ask" ]; then
        # The picker waits for the user, so it shows at the first prompt and
        # not while ~/.bashrc runs.
        __kaeru_ask=
        KAERU_NEW_TAB=1 command kaeru
        # Exit code 4: every tab came back in this window, so this new tab,
        # which only showed the picker, is one too many.
        [ $? -eq 4 ] && exit 0
    fi
    # pwd writes to the file itself, because $(pwd) would start a subshell.
    # Once the file is gone, as when kaeru forgot the tab, it stays gone
    # until the folder changes.
    if [ "$PWD" != "$__kaeru_last_cwd" ] || [ -e "$__kaeru_cwd_file" ]; then
        builtin pwd $__kaeru_pwd 2>/dev/null >"$__kaeru_cwd_file" && __kaeru_last_cwd=$PWD
    fi
    return $status
}

__kaeru_init
unset -f __kaeru_init
