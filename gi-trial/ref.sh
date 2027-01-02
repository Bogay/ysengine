# ref.sh SCENE RAYS [OPTS]: the traced picture and the traced grid of a scene, drawn by the game itself
cd /tmp/gi; G=/home/user/ysengine/target/release/gay
GI_DUMP=/tmp/gi/t/$1.bin GI_WARM=1 bash shot.sh $1 gi dump 90 "$3" >/dev/null
./bake/target/release/bake t/$1.bin t/$1 $2
GI_FILE=384,384,/tmp/gi/t/$1-grid.bin $G shot t/$1-dump --out a/$1-cpu.png --ticks 90 >/dev/null 2>&1
GI_REF=1 GI_FILE=960,540,/tmp/gi/t/$1-ref.bin $G shot t/$1-dump --out a/$1-ref.png --ticks 90 >/dev/null 2>&1
