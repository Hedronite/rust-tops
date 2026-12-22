pub fn bump(x: u8) -> u8 {
    x + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn calls_bump() {
        let _ = super::bump(1);
    }
}
