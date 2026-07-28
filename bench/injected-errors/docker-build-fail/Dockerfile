FROM alpine:3.20
RUN echo "MARKER_EARLY_LAYER_OK_9d1c" && apk update
RUN echo "about to fail" && (echo "MARKER_FAIL_LAYER_b48e injected failure here" && false)
