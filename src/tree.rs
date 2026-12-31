use serde::{Deserialize, Serialize};

/// Cartella generica (query o connessioni): le cartelle si annidano e si raggiungono
/// scendendo per indici di sottocartella.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Folder<T> {
    pub name: String,
    #[serde(default)]
    pub folders: Vec<Folder<T>>,
    #[serde(default, alias = "queries")]
    pub items: Vec<T>,
}

/// Ciò che si trascina: uno o più elementi (cartella, indice) oppure una cartella.
#[derive(Clone)]
pub enum Dragged {
    Items(Vec<(Vec<usize>, usize)>),
    Folder(Vec<usize>),
}

impl<T> Folder<T> {
    pub fn at(&self, path: &[usize]) -> Option<&Self> {
        path.iter().try_fold(self, |f, &i| f.folders.get(i))
    }

    pub fn at_mut(&mut self, path: &[usize]) -> Option<&mut Self> {
        path.iter().try_fold(self, |f, &i| f.folders.get_mut(i))
    }

    /// Sposta elementi (cartella, indice) in fondo a un'altra cartella. `false` se non è cambiato nulla.
    pub fn move_items(&mut self, items: &[(Vec<usize>, usize)], to: &[usize]) -> bool {
        let mut items: Vec<_> = items.iter().filter(|(p, _)| p != to).cloned().collect();
        if self.at(to).is_none() {
            return false;
        }
        // Dal fondo, così le rimozioni non spostano gli indici ancora da usare.
        items.sort();
        items.dedup();
        let mut moved = vec![];
        for (p, i) in items.into_iter().rev() {
            if let Some(f) = self.at_mut(&p)
                && i < f.items.len()
            {
                moved.push(f.items.remove(i));
            }
        }
        let any = !moved.is_empty();
        self.at_mut(to).unwrap().items.extend(moved);
        any
    }

    pub fn apply(&mut self, what: &Dragged, to: &[usize]) -> bool {
        match what {
            Dragged::Items(items) => self.move_items(items, to),
            Dragged::Folder(path) => self.move_folder(path, to),
        }
    }

    /// Sposta una cartella dentro un'altra (non dentro se stessa).
    pub fn move_folder(&mut self, from: &[usize], to: &[usize]) -> bool {
        let Some((&i, parent)) = from.split_last() else {
            return false;
        };
        if to.starts_with(from) || to == parent || self.at(from).is_none() || self.at(to).is_none() {
            return false;
        }
        let folder = self.at_mut(parent).unwrap().folders.remove(i);
        // La rimozione fa scorrere gli indici dei fratelli successivi.
        let mut to = to.to_vec();
        if to.starts_with(parent) && to.len() > parent.len() && to[parent.len()] > i {
            to[parent.len()] -= 1;
        }
        self.at_mut(&to).unwrap().folders.push(folder);
        true
    }

    /// Numero di elementi contenuti, a tutti i livelli.
    pub fn count(&self) -> usize {
        self.items.len() + self.folders.iter().map(Self::count).sum::<usize>()
    }

    pub fn remove_folder(&mut self, path: &[usize]) {
        if let Some((&i, parent)) = path.split_last()
            && let Some(f) = self.at_mut(parent)
            && i < f.folders.len()
        {
            f.folders.remove(i);
        }
    }

    /// Ordine crescente (senza maiuscole) di cartelle ed elementi, a tutti i livelli.
    pub fn sort(&mut self, key: &impl Fn(&T) -> String) {
        self.folders.sort_by_key(|f| f.name.to_lowercase());
        self.items.sort_by_key(|i| key(i).to_lowercase());
        for f in &mut self.folders {
            f.sort(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str, folders: Vec<Folder<u8>>, items: Vec<u8>) -> Folder<u8> {
        Folder { name: name.into(), folders, items }
    }

    #[test]
    fn move_folder_adjusts_indices() {
        let mut r = f("r", vec![f("a", vec![], vec![]), f("b", vec![], vec![]), f("c", vec![], vec![])], vec![]);
        assert!(r.move_folder(&[0], &[2]));
        assert_eq!(r.folders.len(), 2);
        assert_eq!(r.folders[1].folders[0].name, "a");
        assert!(!r.move_folder(&[0], &[0, 0]));
        assert!(!r.move_folder(&[0], &[]));
    }

    #[test]
    fn move_item_and_sort() {
        let mut r = f("r", vec![f("b", vec![], vec![]), f("A", vec![], vec![])], vec![3, 1]);
        assert!(r.move_items(&[(vec![], 0), (vec![], 1)], &[0]));
        r.sort(&|i| i.to_string());
        assert_eq!(r.folders[0].name, "A");
        assert!(r.items.is_empty());
        assert_eq!(r.folders[1].items, vec![1, 3]);
    }
}
