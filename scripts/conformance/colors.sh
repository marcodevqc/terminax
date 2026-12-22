#!/bin/sh
# Colour and attribute fixture. Run inside a Pane: sh scripts/conformance/colors.sh
printf '\n16 colours\n'
for i in 0 1 2 3 4 5 6 7; do printf '\033[4%sm  \033[0m' $i; done; printf '\n'
for i in 0 1 2 3 4 5 6 7; do printf '\033[10%sm  \033[0m' $i; done; printf '\n'

printf '\n256 colours\n'
i=16
while [ $i -lt 256 ]; do
  printf '\033[48;5;%sm \033[0m' $i
  [ $(( (i - 15) % 36 )) -eq 0 ] && printf '\n'
  i=$((i + 1))
done
printf '\n\n24-bit gradient (should be smooth, no banding)\n'
c=0
while [ $c -lt 128 ]; do
  r=$((255 - c * 2)); g=$((c * 2)); b=$((128 + c))
  [ $b -gt 255 ] && b=255
  printf '\033[48;2;%s;%s;%sm \033[0m' $r $g $b
  c=$((c + 1))
done
printf '\n\nAttributes\n'
printf '\033[1mbold\033[0m \033[2mdim\033[0m \033[3mitalic\033[0m \033[4munderline\033[0m \033[4:3mcurly\033[0m \033[4:2mdouble\033[0m \033[4:4mdotted\033[0m \033[9mstrike\033[0m \033[7minverse\033[0m \033[53moverline\033[0m\n'
printf '\033[4:3m\033[58;2;255;80;80mcoloured curly underline\033[0m\n'
printf '\033]8;;https://example.com\033\\OSC 8 hyperlink (Ctrl+click)\033]8;;\033\\\n'
printf '\nLigatures (JetBrains Mono): => != <= >= -> <- :: === !==\n'
