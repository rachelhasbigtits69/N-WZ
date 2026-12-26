# This file is a part of NEO-WZML (github.com/irisXDR/NEO-WZML)

FROM irisxdr/neo-wzml:latest

WORKDIR /usr/src/app

RUN chmod 777 /usr/src/app

COPY requirements.txt .
RUN uv pip install --no-cache-dir -r requirements.txt

COPY . .

# TorrServer: streams torrents for /sleech from a RAM cache
RUN python3 -c "import platform,urllib.request as u; a={'x86_64':'amd64','aarch64':'arm64'}[platform.machine()]; u.urlretrieve('https://github.com/YouROK/TorrServer/releases/download/MatriX.145.1/TorrServer-linux-'+a,'/usr/local/bin/torrserver')" && chmod +x /usr/local/bin/torrserver

CMD ["bash", "start.sh"]
