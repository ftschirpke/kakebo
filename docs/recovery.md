# Recovering vault data without kakebo

Every vault file except `accounts.toml` is a standard
[age](https://age-encryption.org) file. With the vault password, the `age`
command line tool reads them without kakebo.

- `key.age`: the vault key, encrypted with the password.
- every other `*.age` file: JSONL, encrypted with the vault key.

Needs an `age` version that knows the post-quantum key type
(`sudo pacman -S age`, 1.4.0 on Arch in December 2026). The check below
shows whether the installed version does.

## Recover

`$VAULT` is the vault directory. `/dev/shm` is in memory, so the decrypted
key never reaches the disk.

    age -d "$VAULT/key.age" > /dev/shm/kakebo-key.txt
    age -d -i /dev/shm/kakebo-key.txt "$VAULT/categories.jsonl.age"
    age -d -i /dev/shm/kakebo-key.txt "$VAULT/transactions/2026/12.jsonl.age"
    rm /dev/shm/kakebo-key.txt

The first command asks for the vault password. To write a decrypted copy,
add `-o file.jsonl` before the input file.

All files at once, into `$OUT`:

    cd "$VAULT"
    find . -name '*.jsonl.age' | while read -r file; do
        mkdir -p "$OUT/$(dirname "$file")"
        age -d -i /dev/shm/kakebo-key.txt -o "$OUT/${file%.age}" "$file"
    done

## Recovery check with fake data

Run from the repository root.

1. Create a vault from the fake export. Choose a password, then give both
   rows any category:

       cargo run -- /tmp/kakebo-recovery-check import docs/recovery-check/fake-bank.csv

2. No plaintext on disk. Must print nothing:

       grep -r -l -i "fake" /tmp/kakebo-recovery-check

3. Wrong password. Type a wrong one; must fail with an error and print no
   key:

       age -d /tmp/kakebo-recovery-check/key.age

4. Data file without the key. Must fail:

       age -d /tmp/kakebo-recovery-check/transactions/2026/12.jsonl.age

5. Right password. Must print two JSON lines with "Fake Landlord" and
   "Fake Market GmbH":

       age -d /tmp/kakebo-recovery-check/key.age > /dev/shm/kakebo-key.txt
       age -d -i /dev/shm/kakebo-key.txt /tmp/kakebo-recovery-check/transactions/2026/12.jsonl.age

6. Clean up:

       rm /dev/shm/kakebo-key.txt
       rm -r /tmp/kakebo-recovery-check
