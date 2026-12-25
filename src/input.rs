/// Entrada de texto mínima: el cursor siempre está al final.
#[derive(Default)]
pub struct TextInput {
    text: String,
}

impl TextInput {
    pub fn with_text(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn insert(&mut self, c: char) {
        if !c.is_control() {
            self.text.push(c);
        }
    }

    /// Inserta texto pegado, descartando saltos de línea y otros caracteres de control.
    pub fn paste(&mut self, s: &str) {
        self.text.extend(s.chars().filter(|c| !c.is_control()));
    }

    pub fn backspace(&mut self) {
        self.text.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit() {
        let mut i = TextInput::with_text("ab");
        i.insert('c');
        i.insert('\n');
        i.backspace();
        i.backspace();
        assert_eq!(i.text(), "a");
        i.paste("x\ny\r\nz");
        assert_eq!(i.text(), "axyz");
    }
}
