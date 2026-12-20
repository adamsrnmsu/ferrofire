#!/bin/sh
# rtu.sh start|stop NAME IP: the fake RTU NAME (a ferrofire field-device on /w/NAME.xml, bound to IP) in this container.
case $1 in
  start) setsid ferrofire field-device --file /w/$2.xml --control tcp://$3:1340 >/w/$2.out 2>&1 </dev/null & echo $! >/w/$2.pid ;;
  stop) kill "$(cat /w/$2.pid)" ;;
esac
