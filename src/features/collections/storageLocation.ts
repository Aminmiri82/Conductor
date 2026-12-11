import type { CollectionSummary } from "@/features/types";

export function collectionLabel(
  collection: CollectionSummary,
  collections: CollectionSummary[],
) {
  const duplicates = collections.filter(
    (item) => item.name === collection.name,
  );
  if (duplicates.length < 2) return collection.name;
  if (!collection.repository) return collection.name + " · On device";
  const parts = collection.repository.root.split(/[\\/]/);
  for (let count = 1; count <= parts.length; count++) {
    const suffix = parts.slice(-count).join("/");
    if (
      duplicates.every(
        (item) =>
          item.id === collection.id ||
          item.repository?.root.split(/[\\/]/).slice(-count).join("/") !==
            suffix,
      )
    )
      return collection.name + " · " + suffix;
  }
  return collection.name + " · " + collection.repository.root;
}
