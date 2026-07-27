FROM alpine:3.20
RUN apk update && apk add --no-cache curl git bash python3 py3-pip
RUN echo "layer 2: installing more tools" && apk add --no-cache jq nodejs npm
RUN mkdir -p /app && for i in $(seq 1 15); do echo "generated file $i" > /app/file_$i.txt; done && ls -la /app
RUN echo "final layer" && cat /etc/os-release
