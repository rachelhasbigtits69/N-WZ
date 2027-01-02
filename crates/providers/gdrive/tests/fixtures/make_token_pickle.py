"""Writes token.pickle as WZML-X's gen_scripts/gen_token_pickle/script.py:65-73 saves it: google-auth's own
Credentials, pickled with the default protocol. Every value is fake."""

import pickle
from datetime import datetime
from pathlib import Path

from google.oauth2.credentials import Credentials

creds = Credentials(
    token="ya29.fake-access-token",
    refresh_token="1//fake-refresh-token",
    token_uri="https://oauth2.googleapis.com/token",
    client_id="fake-client.apps.googleusercontent.com",
    client_secret="fake-client-secret",
    scopes=["https://www.googleapis.com/auth/drive"],
)
creds.expiry = datetime(2026, 12, 7, 10, 30, 15, 123456)

with open(Path(__file__).with_name("token.pickle"), "wb") as f:
    pickle.dump(creds, f)
