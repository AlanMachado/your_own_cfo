#!/bin/sh
# Creates the development bucket once SeaweedFS answers. Safe to run again.
# WEED: path of the weed binary; MASTER: host:port of the SeaweedFS master.
set -u
until echo 's3.bucket.list' | $WEED shell -master=$MASTER 2>/dev/null | grep -q "^  your-own-cfo"; do
  echo 's3.bucket.create -name your-own-cfo' | $WEED shell -master=$MASTER >/dev/null 2>&1
  sleep 2
done
echo "bucket your-own-cfo ready"
