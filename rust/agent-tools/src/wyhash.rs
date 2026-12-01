const SECRET: [u64; 4] = [
    0xa0761d6478bd642f,
    0xe7037ed1a0b428db,
    0x8ebc6af09c88c6e3,
    0x589965cc75374cc3,
];

fn mum(a: u64, b: u64) -> (u64, u64) {
    let x = u128::from(a).wrapping_mul(u128::from(b));
    (x as u64, (x >> 64) as u64)
}

fn mix(a: u64, b: u64) -> u64 {
    let (lo, hi) = mum(a, b);
    lo ^ hi
}

fn read(bytes: &[u8], at: usize, width: usize) -> u64 {
    let mut word = [0u8; 8];
    word[..width].copy_from_slice(&bytes[at..at + width]);
    u64::from_le_bytes(word)
}

pub fn hash(seed: u64, input: &[u8]) -> u64 {
    let mut state = [seed ^ mix(seed ^ SECRET[0], SECRET[1]); 3];
    let (a, b) = if input.len() <= 16 {
        small_key(input)
    } else {
        let mut i = 0;
        if input.len() >= 48 {
            while i + 48 < input.len() {
                for (lane, value) in state.iter_mut().enumerate() {
                    let left = read(input, i + 16 * lane, 8);
                    let right = read(input, i + 16 * lane + 8, 8);
                    *value = mix(left ^ SECRET[lane + 1], right ^ *value);
                }
                i += 48;
            }
            state[0] ^= state[1] ^ state[2];
        }
        let tail = &input[i..];
        let mut j = 0;
        while j + 16 < tail.len() {
            state[0] = mix(
                read(tail, j, 8) ^ SECRET[1],
                read(tail, j + 8, 8) ^ state[0],
            );
            j += 16;
        }
        (
            read(input, input.len() - 16, 8),
            read(input, input.len() - 8, 8),
        )
    };
    let (a, b) = mum(a ^ SECRET[1], b ^ state[0]);
    mix(a ^ SECRET[0] ^ input.len() as u64, b ^ SECRET[1])
}

fn small_key(input: &[u8]) -> (u64, u64) {
    let len = input.len();
    if len >= 4 {
        let end = len - 4;
        let quarter = (len >> 3) << 2;
        (
            (read(input, 0, 4) << 32) | read(input, quarter, 4),
            (read(input, end, 4) << 32) | read(input, end - quarter, 4),
        )
    } else if len > 0 {
        (
            (u64::from(input[0]) << 16)
                | (u64::from(input[len >> 1]) << 8)
                | u64::from(input[len - 1]),
            0,
        )
    } else {
        (0, 0)
    }
}
