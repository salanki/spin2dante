FROM python:3.13-alpine
RUN apk add --no-cache ffmpeg
# Match the client/hello handshake used by sendspin-rs 0.2.
RUN pip install --no-cache-dir sendspin==7.5.0
COPY sendspin_source/entrypoint.sh /entrypoint.sh
COPY common/generate_reference_signal.py /generate_reference_signal.py
RUN chmod +x /entrypoint.sh
EXPOSE 8927
ENTRYPOINT ["/entrypoint.sh"]
