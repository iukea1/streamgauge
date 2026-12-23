# Expect files

`gauge learn` writes `cloudtrail.yaml` here. It says which fields should be present on each kind of event, learned from your own healthy logs.

The repo ships without one on purpose, because a file learned from someone else's logs would be wrong about yours. Until you add it, every missing field counts as unknown. See [Sources and expected fields](../docs/sources.md).
