CREATE INDEX idx_activity_level ON activity_log(level, id);
CREATE INDEX idx_activity_component ON activity_log(component, id);
CREATE INDEX idx_traffic_hour ON traffic_stats(bucket_hour);
