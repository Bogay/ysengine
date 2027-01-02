# shot.sh SCENE VARIANT NAME TICKS [OPTS]
G=/home/user/ysengine/target/release/gay; cd /tmp/gi
python3 mk.py t/$1-$3 $1 $2 "${5:-{\}}" && $G shot t/$1-$3 --out a/$1-$3.png --ticks $4 --scale ${SCALE:-1} 2>&1 | grep -v "sound-make\|saved\|updates in"
