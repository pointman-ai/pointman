#!/bin/sh
# Router speed test (thread 868, approved by James in [1249]): PyTorch fp32 vs ONNX Runtime int8, one CPU.
# The router is paused for the run and always started again. If anything starts the router meanwhile
# (a deploy), the test stops at once: the server has no room for both models.
cd /opt/message-board/deploy
docker compose stop router
date -u +"stopped %T" > /root/ortbench/result.txt
docker run -d --name ortbench --cpus 1 --memory 2800m -v deploy_router-models:/models -v /root/ortbench:/bench -w /bench \
  -e HF_HOME=/models -e OMP_NUM_THREADS=1 -e HF_HUB_OFFLINE=1 deploy-router:latest \
  sh -c "pip install -q onnxruntime 2>&1 | tail -1; python ortserver.py /bench/${1:-encoder-int8.onnx}" >/dev/null
end=$(( $(date +%s) + 1200 ))
while [ "$(docker inspect -f '{{.State.Running}}' ortbench 2>/dev/null)" = "true" ]; do
  if [ "$(docker inspect -f '{{.State.Running}}' deploy-router-1 2>/dev/null)" = "true" ]; then
    docker kill ortbench >/dev/null; echo "stopped: the router was started during the test" >> /root/ortbench/result.txt; break
  fi
  if [ "$(date +%s)" -gt "$end" ]; then
    docker kill ortbench >/dev/null; echo "stopped: over 20 minutes" >> /root/ortbench/result.txt; break
  fi
  sleep 3
done
docker logs ortbench >> /root/ortbench/result.txt 2>&1
echo "exit $(docker inspect -f '{{.State.ExitCode}}' ortbench)" >> /root/ortbench/result.txt
docker rm -f ortbench >/dev/null 2>&1
docker compose start router
date -u +"router started %T" >> /root/ortbench/result.txt
