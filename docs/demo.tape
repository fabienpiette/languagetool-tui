# Records docs/demo.gif with https://github.com/charmbracelet/vhs: `vhs docs/demo.tape`.
# Needs `grammar` on PATH and a LanguageTool server in ~/.config/grammar/config.toml.
Output docs/demo.gif

Set Shell bash
Set FontSize 18
Set Width 1200
Set Height 460
Set Padding 16
Set TypingSpeed 45ms

Hide
Type "bash --norc --noprofile" Enter
Type "export PS1='$ ' && cd $(mktemp -d) && clear" Enter
Show

Type "grammar edit" Sleep 400ms Enter
Sleep 1s
Type "I ate a apple. This is is fine. He go home yesterday."
# The live check runs 800 ms after the last key.
Sleep 2.5s
# Ctrl-g: "a" and "is is" have one suggestion each and are fixed without asking.
Ctrl+G
Sleep 2s
# "go" has two suggestions: 2 picks "went".
Type "2"
Sleep 2.5s
# Ctrl-q twice (the text is unsaved); quitting copies the text to the clipboard.
Ctrl+Q
Sleep 600ms
Ctrl+Q
Sleep 2s
