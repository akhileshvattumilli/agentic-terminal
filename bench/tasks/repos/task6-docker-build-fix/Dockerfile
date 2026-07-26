FROM alpine:3.20
# BUG: "curl-tool" is not a real alpine package name (the real package is "curl").
RUN apk update && apk add --no-cache curl-tool jq
RUN echo "build ok"
