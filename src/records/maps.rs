//! A map specializes to three private, typed arrays. Positions in the
//! ordered columns are independent of the probing table.
use super::*;

impl Types<'_> {
    pub(super) fn map(&mut self, key: Type, value: Type, at: Span) -> Result<Type> {
        if !key.map_key() {
            let requested = self.label(key);
            return Err(at.issue(Code::TYPE, format!(
                "'{requested}' cannot be a map key, expected Int, String, Bool, a scalar domain or a payload-free enum"
            )).with(serde_json::json!({"requested":requested, "constraint":"mapKey"})));
        }
        if self.has_exclusive(value) {
            return Err(at.issue(
                Code::ESCAPE,
                "an exclusive buffer cannot be stored in a map",
            ));
        }
        if let Some(&id) = self.map_ids.get(&(key, value)) {
            return Ok(Type::Record(id));
        }
        let name = format!("Map[{}, {}]", self.label(key), self.label(value));
        if self.maps.len() >= 4096 || name.len() > 16_384 {
            return Err(at.issue(Code::LIMIT, "map specialization limit exceeded"));
        }
        let columns = [self.array(key, at)?, self.array(value, at)?, Type::ArrayInt];
        let fields = ["keys", "values", "slots"]
            .into_iter()
            .zip(columns)
            .enumerate()
            .map(|(offset, (name, ty))| Field {
                mutable: true,
                name: name.into(),
                ty,
                offset,
            })
            .collect();
        let id = self.records.len();
        self.records.push(Record {
            name,
            fields,
            scalars: columns.to_vec(),
            tagged: false,
        });
        self.maps.insert(id, (key, value, at));
        self.map_ids.insert((key, value), id);
        Ok(Type::Record(id))
    }
}
