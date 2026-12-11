api=http://127.0.0.1:8000
token_file=benchmark/output/fixture/tokens.txt

while true; do
  printf '%s ' "$(date '+%FT%T%z')"
  curl --noproxy '*' --max-time 6 -sS -o /dev/null \
    -H "Authorization: Bearer $(head -n 1 "$token_file")" \
    -w 'HTTP %{http_code} connect=%{time_connect}s first_byte=%{time_starttransfer}s total=%{time_total}s\n' \
    "$api/v1/users/1"
  sleep 1
done
